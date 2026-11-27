//! Remove a known music track from a cutscene's audio ("voice only").
//!
//! The cutscene mix is `voice + g(t) * music(t - lag)`. We have the clean
//! music track and a coarse offset from the fingerprint match, so: find the
//! exact sample lag by cross-correlation, estimate the music's gain in short
//! overlapping blocks (least squares, which also follows ducking under
//! dialogue), and subtract.

use rustfft::{num_complex::Complex32, FftPlanner};

pub const RATE: usize = 48_000;
const BLOCK: usize = 2048;

/// Interleaved stereo i16 -> two f32 channels.
pub fn split(st: &[i16]) -> [Vec<f32>; 2] {
    let n = st.len() / 2;
    let mut l = Vec::with_capacity(n);
    let mut r = Vec::with_capacity(n);
    for c in st.chunks_exact(2) {
        l.push(c[0] as f32);
        r.push(c[1] as f32);
    }
    [l, r]
}

pub fn join(ch: &[Vec<f32>; 2]) -> Vec<i16> {
    ch[0].iter().zip(&ch[1]).flat_map(|(&l, &r)| [l.round().clamp(-32768.0, 32767.0) as i16, r.round().clamp(-32768.0, 32767.0) as i16]).collect()
}

fn mono(ch: &[Vec<f32>; 2], a: usize, b: usize) -> Vec<f32> {
    (a..b.min(ch[0].len())).map(|i| 0.5 * (ch[0][i] + ch[1][i])).collect()
}

/// Lag (in samples, music index = mix index + lag) maximising the
/// normalised cross-correlation within `guess ± search`.
pub fn fine_lag(mix: &[Vec<f32>; 2], music: &[Vec<f32>; 2], at: usize, len: usize, guess: i64, search: usize) -> Option<i64> {
    let a = mono(mix, at, at + len);
    let m0 = (at as i64 + guess - search as i64).max(0) as usize;
    let b = mono(music, m0, m0 + len + 2 * search);
    if a.len() < RATE / 2 || b.len() < a.len() {
        return None;
    }
    let n = (a.len() + b.len()).next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let (f, inv) = (planner.plan_fft_forward(n), planner.plan_fft_inverse(n));
    let mut fa: Vec<Complex32> = a.iter().map(|&x| Complex32::new(x, 0.0)).chain(std::iter::repeat(Complex32::new(0.0, 0.0))).take(n).collect();
    let mut fb: Vec<Complex32> = b.iter().map(|&x| Complex32::new(x, 0.0)).chain(std::iter::repeat(Complex32::new(0.0, 0.0))).take(n).collect();
    f.process(&mut fa);
    f.process(&mut fb);
    // PHAT weighting: sharp peak even with voice on top
    let mut x: Vec<Complex32> = fa.iter().zip(&fb).map(|(p, q)| {
        let c = p.conj() * q;
        c / (c.norm() + 1e-9)
    }).collect();
    inv.process(&mut x);
    let max_k = b.len() - a.len();
    let k = (0..=max_k).max_by(|&i, &j| x[i].re.total_cmp(&x[j].re))?;
    Some(m0 as i64 + k as i64 - at as i64)
}

/// Subtract `music` (shifted by `lag`) from `mix` between `from..to` samples,
/// with a per-block least-squares gain. Returns the residual energy ratio
/// (after / before) over that span, a measure of how much was removed.
pub fn subtract(mix: &mut [Vec<f32>; 2], music: &[Vec<f32>; 2], lag: i64, from: usize, to: usize) -> f64 {
    let hop = BLOCK / 2;
    let win: Vec<f32> = (0..BLOCK).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / BLOCK as f32).sin().powi(2)).collect();
    let (mut before, mut after) = (0f64, 0f64);
    for c in 0..2 {
        let n = mix[c].len();
        let to = to.min(n);
        let mut out = vec![0f32; n];
        let mut wsum = vec![0f32; n];
        let mut start = from.saturating_sub(BLOCK);
        while start + BLOCK <= to + BLOCK && start < n {
            let (mut xy, mut yy) = (0f64, 0f64);
            for i in 0..BLOCK {
                let t = start + i;
                let mi = t as i64 + lag;
                if t >= n || mi < 0 || mi as usize >= music[c].len() {
                    continue;
                }
                let y = music[c][mi as usize] as f64;
                xy += mix[c][t] as f64 * y;
                yy += y * y;
            }
            let g = if yy > 1e3 { (xy / yy).clamp(0.0, 2.0) as f32 } else { 0.0 };
            for i in 0..BLOCK {
                let t = start + i;
                if t >= n {
                    break;
                }
                let mi = t as i64 + lag;
                let y = if mi >= 0 && (mi as usize) < music[c].len() { music[c][mi as usize] } else { 0.0 };
                out[t] += win[i] * g * y;
                wsum[t] += win[i];
            }
            start += hop;
        }
        for t in from..to {
            let est = if wsum[t] > 1e-3 { out[t] / wsum[t] } else { 0.0 };
            before += (mix[c][t] as f64).powi(2);
            mix[c][t] -= est;
            after += (mix[c][t] as f64).powi(2);
        }
    }
    if before > 0.0 {
        after / before
    } else {
        1.0
    }
}

/// Spectral subtraction: remove the music's magnitude per frequency bin
/// (gain fitted per bin over ~1 s), keep the mix phase. Tolerates a music
/// copy that was re-mixed (EQ / reverb) where plain subtraction cannot.
pub fn subtract_spectral(mix: &mut [Vec<f32>; 2], music: &[Vec<f32>; 2], lag: i64, from: usize, to: usize, over: f32) -> f64 {
    const N: usize = 2048;
    const H: usize = 512;
    let mut planner = FftPlanner::<f32>::new();
    let (fwd, inv) = (planner.plan_fft_forward(N), planner.plan_fft_inverse(N));
    let win: Vec<f32> = (0..N).map(|i| (std::f32::consts::PI * (i as f32 + 0.5) / N as f32).sin().powi(2)).collect();
    let (mut before, mut after) = (0f64, 0f64);
    for c in 0..2 {
        let n = mix[c].len();
        let (from, to) = (from.min(n), to.min(n));
        let frames: Vec<usize> = (from.saturating_sub(N)..to).step_by(H).collect();
        let stft = |src: &[f32], off: i64| -> Vec<Vec<Complex32>> {
            frames
                .iter()
                .map(|&s| {
                    let mut b: Vec<Complex32> = (0..N)
                        .map(|i| {
                            let t = s as i64 + i as i64 + off;
                            let v = if t >= 0 && (t as usize) < src.len() { src[t as usize] } else { 0.0 };
                            Complex32::new(v * win[i], 0.0)
                        })
                        .collect();
                    fwd.process(&mut b);
                    b
                })
                .collect()
        };
        let x = stft(&mix[c], 0);
        let m = stft(&music[c], lag);
        let nb = N / 2 + 1;
        // per-bin gain over a sliding ~1 s window: sum|X||M| / sum|M|^2
        let span = 48_000 / H;
        let mut out = vec![0f32; n];
        let mut wsum = vec![0f32; n];
        for (k, &s) in frames.iter().enumerate() {
            let (a, b) = (k.saturating_sub(span / 2), (k + span / 2).min(frames.len()));
            let mut y = x[k].clone();
            for f in 0..nb {
                let (mut xm, mut mm) = (0f32, 0f32);
                for j in a..b {
                    let mv = m[j][f].norm();
                    xm += x[j][f].norm() * mv;
                    mm += mv * mv;
                }
                let g = if mm > 1e-6 { (xm / mm).min(4.0) } else { 0.0 };
                let mag = x[k][f].norm();
                let new = (mag - over * g * m[k][f].norm()).max(0.08 * mag);
                let scale = if mag > 1e-9 { new / mag } else { 0.0 };
                y[f] *= scale;
                if f > 0 && f < N / 2 {
                    y[N - f] = y[f].conj();
                }
            }
            inv.process(&mut y);
            for i in 0..N {
                let t = s + i;
                if t < n {
                    out[t] += y[i].re / N as f32 * win[i];
                    wsum[t] += win[i] * win[i];
                }
            }
        }
        for t in from..to {
            if wsum[t] > 1e-3 {
                before += (mix[c][t] as f64).powi(2);
                mix[c][t] = out[t] / wsum[t];
                after += (mix[c][t] as f64).powi(2);
            }
        }
    }
    if before > 0.0 {
        after / before
    } else {
        1.0
    }
}

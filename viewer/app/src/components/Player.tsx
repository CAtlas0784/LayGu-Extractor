import { useEffect, useRef, useState } from 'react';
import { Download, FolderOpen, Loader2, X, AlertTriangle, ChevronLeft, ChevronRight, Music2 } from 'lucide-react';
import { api, fileUrl, formatBytes, formatTime, trackTitle, type GameSlug, type Item, type MusicItem, type PlayInfo } from '@/lib/api';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';

interface PlayerProps {
  game: GameSlug;
  item: Item;
  preferredChannel: number | null;
  onPreferChannel: (ch: number) => void;
  onClose: () => void;
  onExport: (items: Item[]) => void;
  onPrev: () => void;
  onNext: () => void;
  /** Seconds to start from (e.g. opened from a music track). */
  startAt?: number;
  /** Known music tracks by key, for names. */
  tracks: Map<string, MusicItem>;
  onOpenMusic: (key: string) => void;
}

export function Player({ game, item, preferredChannel, onPreferChannel, onClose, onExport, onPrev, onNext, startAt, tracks, onOpenMusic }: PlayerProps) {
  const t = useT();
  const [play, setPlay] = useState<PlayInfo | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const videoRef = useRef<HTMLVideoElement>(null);
  const resumeAt = useRef(0);

  const channel =
    item.audio.length === 0
      ? null
      : item.audio.some((a) => a.channel === preferredChannel)
        ? preferredChannel
        : item.audio[0].channel;

  useEffect(() => {
    let alive = true;
    setError(null);
    setBusy(true);
    api
      .preparePlay(game, item.rel, channel)
      .then((p) => alive && setPlay(p))
      .catch((e) => alive && setError(String(e)))
      .finally(() => alive && setBusy(false));
    return () => {
      alive = false;
    };
  }, [game, item.rel, channel]);

  // new item resets the resume point; a language switch keeps it
  useEffect(() => {
    resumeAt.current = startAt ?? 0;
  }, [item.rel, startAt]);

  const seek = (sec: number) => {
    const v = videoRef.current;
    if (!v) return;
    v.currentTime = sec;
    v.play();
  };

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
      if (e.key === 'ArrowRight' && e.altKey) onNext();
      if (e.key === 'ArrowLeft' && e.altKey) onPrev();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose, onNext, onPrev]);

  const switchChannel = (ch: number) => {
    if (videoRef.current) resumeAt.current = videoRef.current.currentTime;
    onPreferChannel(ch);
  };

  return (
    <div className="fixed inset-0 z-40 flex bg-black/80 backdrop-blur-sm" onClick={onClose}>
      <div
        className="m-auto flex max-h-[94vh] flex-col overflow-hidden rounded-2xl bg-chrome shadow-2xl"
        // as wide as a 16:9 video that fits the viewport height, plus the 288px sidebar
        style={{ width: 'min(94vw, calc((94vh - 64px) * 16 / 9 + 288px))' }}
        onClick={(e) => e.stopPropagation()}
      >
        <div className="flex items-center gap-3 px-5 py-3">
          <button onClick={onPrev} className="rounded-lg p-1.5 text-fg-2 hover:bg-hover hover:text-fg" aria-label="previous">
            <ChevronLeft size={18} />
          </button>
          <button onClick={onNext} className="rounded-lg p-1.5 text-fg-2 hover:bg-hover hover:text-fg" aria-label="next">
            <ChevronRight size={18} />
          </button>
          <div className="min-w-0">
            <div className="truncate text-base font-medium">{item.name}</div>
            <div className="truncate font-mono text-[11px] text-fg-3">{item.rel}</div>
          </div>
          <div className="ml-auto flex items-center gap-2">
            <button
              onClick={() => onExport([item])}
              className="flex items-center gap-1.5 rounded-lg bg-white px-3 py-1.5 text-sm font-medium text-black hover:bg-white/90"
            >
              <Download size={15} /> {t.export}
            </button>
            <button onClick={onClose} className="rounded-lg p-1.5 text-fg-2 hover:bg-hover hover:text-fg" aria-label={t.close}>
              <X size={18} />
            </button>
          </div>
        </div>

        <div className="flex min-h-0 flex-1">
          <div className="relative flex min-w-0 flex-1 items-center justify-center bg-black">
            {play && !error && (
              <video
                ref={videoRef}
                key={play.path}
                src={fileUrl(play.path)}
                controls
                autoPlay
                onLoadedMetadata={(e) => {
                  if (resumeAt.current > 0) e.currentTarget.currentTime = resumeAt.current;
                }}
                className="max-h-[78vh] w-full"
              />
            )}
            {busy && (
              <div className="absolute inset-0 flex flex-col items-center justify-center gap-3 bg-black/70 text-fg-2">
                <Loader2 className="animate-spin" size={28} />
                <span className="text-sm">{t.preparing}</span>
              </div>
            )}
            {error && (
              <div className="flex max-w-lg flex-col items-center gap-2 p-8 text-center text-sm text-fg-2">
                <AlertTriangle className="text-warn" size={28} />
                <span className="break-all">{error}</span>
              </div>
            )}
          </div>

          <aside className="flex w-72 shrink-0 flex-col gap-5 overflow-y-auto p-5 text-sm">
            <section>
              <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-fg-3">{t.audio}</h3>
              {item.audio.length === 0 ? (
                <div className="text-fg-3">{t.noAudio}</div>
              ) : (
                <div className="flex flex-wrap gap-1.5">
                  {item.audio.map((a) => (
                    <button
                      key={a.channel}
                      onClick={() => switchChannel(a.channel)}
                      className={cn(
                        'rounded-lg px-2.5 py-1 text-xs transition-colors',
                        a.channel === channel ? 'bg-white text-black' : 'bg-hover text-fg-2 hover:text-fg',
                      )}
                    >
                      {a.title}
                    </button>
                  ))}
                </div>
              )}
            </section>
            <section>
              <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-fg-3">{t.musicInCutscene}</h3>
              {item.music.length > 0 ? (
                <ul className="flex flex-col gap-1">
                  {item.music.map((m) => {
                    const tr = tracks.get(m.track);
                    return (
                      <li key={m.track} className="rounded-lg bg-white/[0.03] px-3 py-2">
                        <button
                          onClick={() => onOpenMusic(m.track)}
                          className="flex w-full items-center gap-1.5 text-left text-[13px] hover:text-accent"
                          title={t.openInMusic}
                        >
                          <Music2 size={13} className="shrink-0 text-accent" />
                          <span className="truncate">{tr ? trackTitle(tr) : m.track}</span>
                        </button>
                        <button onClick={() => seek(m.at)} className="mt-0.5 text-[11px] tabular-nums text-fg-3 hover:text-fg" title={t.playFrom}>
                          {formatTime(m.at)}–{formatTime(m.until)}
                        </button>
                      </li>
                    );
                  })}
                </ul>
              ) : (
                <div className="text-xs leading-relaxed text-fg-3">{item.music_analyzed ? t.noMusicFound : t.notAnalyzedYet}</div>
              )}
            </section>
            <section>
              <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-fg-3">{t.details}</h3>
              <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1.5 text-[13px]">
                <Row k={t.category} v={item.category} />
                <Row k={t.firstSeen} v={item.first_seen_version ?? t.baseline} />
                {item.changed_version && <Row k={t.changedBadge} v={item.changed_version} />}
                {item.video_id != null && <Row k="VideoID" v={String(item.video_id)} mono />}
                <Row k={t.codec} v={(item.codec ?? '?').toUpperCase()} />
                <Row k={t.size} v={formatBytes(item.size)} />
                <Row k={t.encryption} v={item.encryption} />
                <Row k={t.keySource} v={play?.plan && play.plan !== 'cached' ? play.plan : item.key_source} />
              </dl>
              {item.caption && <div className="mt-2 break-all font-mono text-[10px] text-fg-3">{item.caption}</div>}
            </section>
            {play && (
              <button
                onClick={() => api.reveal(play.path)}
                className="flex items-center gap-1.5 self-start rounded-lg bg-hover px-3 py-1.5 text-xs text-fg-2 hover:text-fg"
              >
                <FolderOpen size={14} /> {t.reveal}
              </button>
            )}
          </aside>
        </div>
      </div>
    </div>
  );
}

function Row({ k, v, mono }: { k: string; v: string; mono?: boolean }) {
  return (
    <>
      <dt className="text-fg-3">{k}</dt>
      <dd className={cn('min-w-0 break-words text-fg', mono && 'font-mono')}>{v}</dd>
    </>
  );
}

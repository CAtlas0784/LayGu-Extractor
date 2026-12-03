import { useEffect, useState, type RefObject } from 'react';
import { listen } from '@tauri-apps/api/event';
import { Captions } from 'lucide-react';
import { api, fileUrl, type GameSlug, type SubtitleData } from '@/lib/api';
import { useT } from '@/lib/i18n';

const LANGUAGE_NAMES: Record<string, string> = {
  th: 'ไทย',
  en: 'English',
  jp: '日本語',
  kr: '한국어',
  cn: '简体中文',
  chs: '简体中文',
  cht: '繁體中文',
  de: 'Deutsch',
  es: 'Español',
  fr: 'Français',
  id: 'Bahasa Indonesia',
  it: 'Italiano',
  tr: 'Türkçe',
  pt: 'Português',
  ru: 'Русский',
  vi: 'Tiếng Việt',
};

export const languageName = (code: string) => LANGUAGE_NAMES[code] ?? code.toUpperCase();

const fonts = new Map<string, Promise<void>>();

/** Register the game's own font for a language (read from the install). */
function loadGameFont(family: string, game: GameSlug, lang: string) {
  if (fonts.has(family)) return;
  const request = api
    .subtitleFont(game, lang)
    .then(async (path) => {
      if (!path) return;
      const face = await new FontFace(family, `url("${fileUrl(path)}")`).load();
      document.fonts.add(face);
    })
    .catch((e) => {
      fonts.delete(family);
      console.warn('game font not loaded', e);
    });
  fonts.set(family, request);
}

/**
 * Subtitle state of the video being watched. `videoKey` changes when the video
 * element does.
 */
export function useSubtitles(game: GameSlug, rel: string, channel: number | null, video: RefObject<HTMLVideoElement | null>, videoKey: string | undefined) {
  const [on, setOn] = useState(() => localStorage.getItem('laygu.subs') !== '0');
  const [wanted, setWanted] = useState(() => localStorage.getItem('laygu.subLang'));
  const [data, setData] = useState<(SubtitleData & { rel: string }) | null>(null);
  const [text, setText] = useState('');
  const [round, setRound] = useState(0);

  // the first read of a game can finish while a video is open
  useEffect(() => {
    const off = listen<string>('subtitles-updated', (e) => e.payload === game && setRound((n) => n + 1));
    return () => void off.then((f) => f());
  }, [game]);

  useEffect(() => {
    localStorage.setItem('laygu.subs', on ? '1' : '0');
  }, [on]);

  useEffect(() => {
    let alive = true;
    api
      .getSubtitles(game, rel, wanted, channel)
      .then((d) => alive && setData({ ...d, rel }))
      .catch((e) => console.warn('subtitles', e));
    return () => {
      alive = false;
    };
  }, [game, rel, wanted, channel, round]);

  const current = data?.rel === rel ? data : null;
  const supported = (current?.languages.length ?? 0) > 0;
  const lang = current?.lang ?? null;
  const font = lang ? `GameFont-${game}-${lang}` : undefined;

  useEffect(() => {
    if (font && lang) loadGameFont(font, game, lang);
  }, [font, game, lang]);

  // follow the video frame by frame; React only re-renders when the line changes
  useEffect(() => {
    setText('');
    if (!on || !current?.cues.length) return;
    let frame = 0;
    const tick = () => {
      const at = video.current?.currentTime ?? -1;
      setText(current.cues.filter((c) => at >= c.start && at < c.end).map((c) => c.text).join('\n'));
      frame = requestAnimationFrame(tick);
    };
    tick();
    return () => cancelAnimationFrame(frame);
  }, [video, videoKey, current, on]);

  const pick = (lang: string) => {
    localStorage.setItem('laygu.subLang', lang);
    setWanted(lang);
  };

  return { supported, on, setOn, data: current, text, font, pick };
}

/**
 * The line on screen, drawn over the video. Sized from the container width, so
 * the parent needs `[container-type:inline-size]`.
 */
export function SubtitleOverlay({ text, font }: { text: string; font?: string }) {
  if (!text) return null;
  return (
    <div className="game-subtitle" style={font ? { fontFamily: `'${font}', 'Leelawadee UI', sans-serif` } : undefined}>
      {text}
    </div>
  );
}

export function SubtitleControls({ subs }: { subs: ReturnType<typeof useSubtitles> }) {
  const t = useT();
  const { on, setOn, data, pick } = subs;
  if (!subs.supported) return null;
  return (
    <section className="-mt-2 flex flex-col gap-2">
      <div className="flex items-center gap-2">
        <label className="flex cursor-pointer items-center gap-2 text-[13px]">
          <input type="checkbox" checked={on} onChange={(e) => setOn(e.target.checked)} className="accent-[var(--color-accent)]" />
          <Captions size={13} className="text-accent" />
          {t.subtitles}
        </label>
        {on && data && data.languages.length > 0 && (
          <select
            value={data.lang ?? ''}
            onChange={(e) => pick(e.target.value)}
            aria-label={t.subtitles}
            className="ml-auto rounded-lg bg-hover px-2 py-1 text-xs text-fg"
          >
            {data.languages.map((l) => (
              <option key={l} value={l} className="bg-chrome">
                {languageName(l)}
              </option>
            ))}
          </select>
        )}
      </div>
      {on && data && data.cues.length === 0 && <div className="pl-6 text-[11px] text-fg-3">{t.noSubtitles}</div>}
      {on && data && data.languages.length === 1 && <div className="pl-6 text-[11px] leading-relaxed text-fg-3">{t.subtitleLangHint}</div>}
    </section>
  );
}

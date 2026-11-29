import { useEffect, useState } from 'react';
import { api, type GameSlug, type Settings } from '@/lib/api';
import { Check } from '@/components/ExportDialog';
import { languageName } from '@/components/Subtitles';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';

/** Subtitle options of the video export dialog: any number of languages. */
export function SubtitleExport({ game, settings, onChange }: { game: GameSlug; settings: Settings; onChange: (s: Settings) => void }) {
  const t = useT();
  const [languages, setLanguages] = useState<string[]>([]);

  useEffect(() => {
    let alive = true;
    api
      .getSubtitles(game, null, null)
      .then((d) => alive && setLanguages(d.languages))
      .catch((e) => console.warn('subtitles', e));
    return () => {
      alive = false;
    };
  }, [game]);

  if (languages.length === 0) return null;
  const picked = settings.export_subtitles;
  const toggle = (l: string) =>
    onChange({ ...settings, export_subtitles: picked.includes(l) ? picked.filter((x) => x !== l) : [...picked, l] });

  return (
    <section className="flex flex-col gap-2">
      <div className="flex flex-wrap items-center gap-1.5">
        <span className="mr-1.5 text-xs font-medium text-fg-3">{t.exportSubtitles}</span>
        {languages.map((l) => (
          <button
            key={l}
            onClick={() => toggle(l)}
            aria-pressed={picked.includes(l)}
            className={cn('rounded-lg px-2.5 py-1 text-xs transition-colors', picked.includes(l) ? 'bg-white text-black' : 'bg-hover text-fg-2 hover:text-fg')}
          >
            {languageName(l)}
          </button>
        ))}
      </div>
      <div className="text-xs text-fg-3">{t.exportSubtitlesHint}</div>
      {picked.length > 0 && <Check checked={settings.export_srt} onChange={(v) => onChange({ ...settings, export_srt: v })} label={t.exportSrt} />}
    </section>
  );
}

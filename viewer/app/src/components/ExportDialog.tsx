import { useEffect } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { Download, FolderOpen, X } from 'lucide-react';
import { formatBytes, type Item, type Settings } from '@/lib/api';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';

interface ExportDialogProps {
  items: Item[];
  settings: Settings;
  /** Persist a change to the export preferences. */
  onChange: (s: Settings) => void;
  onStart: () => void;
  onClose: () => void;
}

/**
 * One place to confirm an export: what goes out, where it lands and how.
 * The folder is remembered, so repeat exports are a single click.
 */
export function ExportDialog({ items, settings, onChange, onStart, onClose }: ExportDialogProps) {
  const t = useT();
  const dir = settings.export_dir;
  const total = items.reduce((n, i) => n + i.size, 0);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  const pick = async () => {
    const d = (await open({ directory: true, defaultPath: dir ?? undefined })) as string | null;
    if (d) onChange({ ...settings, export_dir: d });
  };

  return (
    <div className="fixed inset-0 z-50 flex bg-black/70 backdrop-blur-sm" onClick={onClose}>
      <div className="m-auto flex w-[480px] flex-col gap-5 rounded-2xl bg-chrome p-6 shadow-2xl" onClick={(e) => e.stopPropagation()}>
        <div className="flex items-start gap-3">
          <div>
            <h2 className="text-base font-semibold">{t.exportTitle}</h2>
            <div className="text-xs text-fg-3">
              {items.length} {t.exportCount} · {t.size} {formatBytes(total)}
            </div>
          </div>
          <button onClick={onClose} className="ml-auto rounded-lg p-1 text-fg-3 hover:bg-hover hover:text-fg" aria-label={t.close}>
            <X size={16} />
          </button>
        </div>

        <ul className="max-h-32 overflow-y-auto rounded-lg bg-white/[0.03] px-3 py-2 font-mono text-[11px] text-fg-2">
          {items.slice(0, 200).map((i) => (
            <li key={i.rel} className="truncate">
              {i.stem}
            </li>
          ))}
          {items.length > 200 && <li className="text-fg-3">… +{items.length - 200}</li>}
        </ul>

        <section className="flex flex-col gap-2">
          <label className="text-xs font-medium text-fg-3">{t.exportTo}</label>
          <div className="flex items-center gap-2">
            <div className={cn('min-w-0 flex-1 truncate rounded-lg bg-white/5 px-3 py-2 font-mono text-xs', dir ? 'text-fg' : 'text-fg-3')} title={dir ?? ''}>
              {dir ?? t.noFolder}
            </div>
            <button onClick={pick} className="flex shrink-0 items-center gap-1.5 rounded-lg bg-hover px-3 py-2 text-xs text-fg-2 hover:text-fg">
              <FolderOpen size={14} /> {t.chooseFolder}
            </button>
          </div>
        </section>

        <section className="flex items-center gap-3">
          <span className="text-xs font-medium text-fg-3">{t.format}</span>
          <div className="flex rounded-lg bg-white/5 p-0.5">
            {(['mp4', 'mkv'] as const).map((f) => (
              <button
                key={f}
                onClick={() => onChange({ ...settings, export_format: f })}
                className={cn(
                  'rounded-md px-3 py-1 text-xs uppercase transition-colors',
                  settings.export_format === f ? 'bg-white text-black' : 'text-fg-2 hover:text-fg',
                )}
              >
                {f}
              </button>
            ))}
          </div>
        </section>

        <label className="flex cursor-pointer items-start gap-2.5 text-sm">
          <input
            type="checkbox"
            checked={settings.export_skip_existing}
            onChange={(e) => onChange({ ...settings, export_skip_existing: e.target.checked })}
            className="mt-0.5 accent-[var(--color-accent)]"
          />
          <span>
            {t.skipExisting}
            <span className="block text-xs text-fg-3">{t.skipExistingHint}</span>
          </span>
        </label>

        <button
          onClick={onStart}
          disabled={!dir || items.length === 0}
          className="flex items-center justify-center gap-2 rounded-lg bg-white py-2.5 text-sm font-medium text-black hover:bg-white/90 disabled:cursor-not-allowed disabled:opacity-40"
        >
          <Download size={15} /> {t.startExport} ({items.length})
        </button>
      </div>
    </div>
  );
}

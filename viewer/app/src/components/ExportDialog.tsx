import { useEffect, type ReactNode } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { Download, FolderOpen, X } from 'lucide-react';
import { type Settings } from '@/lib/api';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';

interface ExportDialogProps<F extends string> {
  /** Names of what goes out, one per line. */
  names: string[];
  /** Second header line, e.g. "56 items · 1.6 GB". */
  summary: string;
  formats: readonly F[];
  format: F;
  onFormat: (f: F) => void;
  settings: Settings;
  /** Persist a change to the export preferences (folder, skip-existing). */
  onChange: (s: Settings) => void;
  onStart: () => void;
  onClose: () => void;
  /** Extra options shown above the export button. */
  extra?: ReactNode;
}

/**
 * One place to confirm an export: what goes out, where it lands and how.
 * The folder is remembered, so repeat exports are a single click.
 */
export function ExportDialog<F extends string>({ names, summary, formats, format, onFormat, settings, onChange, onStart, onClose, extra }: ExportDialogProps<F>) {
  const t = useT();
  const dir = settings.export_dir;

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
            <div className="text-xs text-fg-3">{summary}</div>
          </div>
          <button onClick={onClose} className="ml-auto rounded-lg p-1 text-fg-3 hover:bg-hover hover:text-fg" aria-label={t.close}>
            <X size={16} />
          </button>
        </div>

        <ul className="max-h-32 overflow-y-auto rounded-lg bg-white/[0.03] px-3 py-2 font-mono text-[11px] text-fg-2">
          {names.slice(0, 200).map((n, i) => (
            <li key={i} className="truncate">
              {n}
            </li>
          ))}
          {names.length > 200 && <li className="text-fg-3">… +{names.length - 200}</li>}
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
            {formats.map((f) => (
              <button
                key={f}
                onClick={() => onFormat(f)}
                className={cn('rounded-md px-3 py-1 text-xs uppercase transition-colors', format === f ? 'bg-white text-black' : 'text-fg-2 hover:text-fg')}
              >
                {f}
              </button>
            ))}
          </div>
        </section>

        <Check checked={settings.export_skip_existing} onChange={(v) => onChange({ ...settings, export_skip_existing: v })} label={t.skipExisting} hint={t.skipExistingHint} />
        {extra}

        <button
          onClick={onStart}
          disabled={!dir || names.length === 0}
          className="flex items-center justify-center gap-2 rounded-lg bg-white py-2.5 text-sm font-medium text-black hover:bg-white/90 disabled:cursor-not-allowed disabled:opacity-40"
        >
          <Download size={15} /> {t.startExport} ({names.length})
        </button>
      </div>
    </div>
  );
}

export function Check({ checked, onChange, label, hint }: { checked: boolean; onChange: (v: boolean) => void; label: string; hint?: string }) {
  return (
    <label className="flex cursor-pointer items-start gap-2.5 text-sm">
      <input type="checkbox" checked={checked} onChange={(e) => onChange(e.target.checked)} className="mt-0.5 accent-[var(--color-accent)]" />
      <span>
        {label}
        {hint && <span className="block text-xs text-fg-3">{hint}</span>}
      </span>
    </label>
  );
}

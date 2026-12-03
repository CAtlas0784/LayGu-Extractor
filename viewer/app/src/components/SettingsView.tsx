import { useEffect, useState, type ReactNode } from 'react';
import { open } from '@tauri-apps/plugin-dialog';
import { CheckCircle2, CloudDownload, FileJson, FolderOpen, Loader2, XCircle } from 'lucide-react';
import { api, type GameInfo, type GameSlug, type KeyInfo, type Settings, type ToolsInfo } from '@/lib/api';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';

interface Props {
  /** Game being viewed; imported key files belong to it. */
  game: GameSlug;
  games: GameInfo[];
  settings: Settings;
  onSaved: (s: Settings) => void;
  toast: (msg: string, kind?: 'ok' | 'bad') => void;
}

export function SettingsView({ game, games, settings, onSaved, toast }: Props) {
  const t = useT();
  const [s, setS] = useState<Settings>(settings);
  const [tools, setTools] = useState<ToolsInfo | null>(null);
  const [keys, setKeys] = useState<KeyInfo | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  useEffect(() => setS(settings), [settings]);
  useEffect(() => {
    api.toolsInfo().then(setTools);
    api.keyInfo().then(setKeys);
  }, [settings]);

  const pickDir = async (cur?: string | null) => (await open({ directory: true, defaultPath: cur ?? undefined })) as string | null;
  const pickFile = async (ext: string[]) => (await open({ multiple: false, filters: [{ name: ext.join(','), extensions: ext }] })) as string | null;

  const save = async (next = s) => {
    setBusy('save');
    try {
      await api.saveSettings(next);
      onSaved(next);
      toast(t.saved);
    } catch (e) {
      toast(String(e), 'bad');
    } finally {
      setBusy(null);
    }
  };

  const labelsFor = (g: string, chans: number[]) =>
    chans.map((c) => (
      <label key={c} className="flex items-center gap-2 text-xs text-fg-3">
        <span className="w-12">ch {c}</span>
        <input
          className="h-8 flex-1 rounded-lg bg-white/5 px-2 text-sm text-fg outline-none focus:ring-1 focus:ring-accent/60"
          value={s.audio_labels[g]?.[String(c)] ?? ''}
          placeholder={g === 'hsr' || g === 'genshin' || g === 'zzz' ? ['Chinese', 'English', 'Japanese', 'Korean'][c] ?? `Track ${c}` : `Track ${c}`}
          onChange={(e) =>
            setS({ ...s, audio_labels: { ...s.audio_labels, [g]: { ...(s.audio_labels[g] ?? {}), [String(c)]: e.target.value } } })
          }
        />
      </label>
    ));

  return (
    <div className="h-full overflow-y-auto">
      <div className="mx-auto flex max-w-3xl flex-col gap-6 px-8 py-8">
        <h1 className="text-2xl font-semibold">{t.settings}</h1>

        <Section title={t.gamePaths}>
          {games.map((g) => (
            <div key={g.id} className="flex flex-col gap-1.5">
              <div className="flex items-center gap-2 text-sm">
                {g.installed ? <CheckCircle2 size={15} className="text-ok" /> : <XCircle size={15} className="text-bad" />}
                <span className="font-medium">{g.title}</span>
                {g.version && <span className="font-mono text-xs text-fg-3">v{g.version}</span>}
                <span className="ml-auto text-xs text-fg-3">
                  {g.count} {t.files}
                </span>
              </div>
              <div className="flex gap-2">
                <input
                  className="h-9 flex-1 rounded-lg bg-white/5 px-3 font-mono text-xs text-fg outline-none placeholder:text-fg-3 focus:ring-1 focus:ring-accent/60"
                  value={s.game_roots[g.id] ?? ''}
                  placeholder={g.root ? `${t.auto}: ${g.root}` : t.auto}
                  onChange={(e) => {
                    const roots = { ...s.game_roots };
                    if (e.target.value) roots[g.id] = e.target.value;
                    else delete roots[g.id];
                    setS({ ...s, game_roots: roots });
                  }}
                />
                <Btn
                  onClick={async () => {
                    const d = await pickDir(s.game_roots[g.id] ?? g.root);
                    if (d) setS({ ...s, game_roots: { ...s.game_roots, [g.id]: d } });
                  }}
                >
                  <FolderOpen size={14} /> {t.browse}
                </Btn>
              </div>
            </div>
          ))}
        </Section>

        <Section title={t.keys}>
          {keys && (
            <div className="grid grid-cols-3 gap-2 text-xs">
              {Object.entries(keys.counts).map(([k, v]) => (
                <div key={k} className="rounded-lg bg-well px-3 py-2">
                  <div className="text-fg-3">{k.replace('_', ' ')}</div>
                  <div className="font-mono text-base text-fg">{v}</div>
                </div>
              ))}
            </div>
          )}
          {keys?.catalog_updated && (
            <div className="text-xs text-fg-3">hoyo-files · {new Date(keys.catalog_updated * 1000).toLocaleString()}</div>
          )}
          <div className="flex gap-2">
            <Btn
              disabled={busy === 'keys'}
              onClick={async () => {
                setBusy('keys');
                try {
                  const k = await api.refreshKeys();
                  setKeys(k);
                  toast(`${t.refreshKeys}: OK`);
                  await api.scan();
                } catch (e) {
                  toast(String(e), 'bad');
                } finally {
                  setBusy(null);
                }
              }}
            >
              {busy === 'keys' ? <Loader2 size={14} className="animate-spin" /> : <CloudDownload size={14} />} {t.refreshKeys}
            </Btn>
            <Btn
              onClick={async () => {
                const f = await pickFile(['json']);
                if (!f) return;
                try {
                  const r = await api.importKeys(game, f);
                  toast(`${t.importKeys} ${r}`);
                  setKeys(await api.keyInfo());
                } catch (e) {
                  toast(String(e), 'bad');
                }
              }}
            >
              <FileJson size={14} /> {t.importKeys}
            </Btn>
          </div>
        </Section>

        <Section title={t.tools}>
          {(['ffmpeg', 'vgmstream'] as const).map((k) => (
            <div key={k} className="flex flex-col gap-1.5">
              <div className="flex items-center gap-2 text-sm">
                {tools?.[`${k}_ok`] ? <CheckCircle2 size={15} className="text-ok" /> : <XCircle size={15} className="text-bad" />}
                <span>{k}</span>
              </div>
              <div className="flex gap-2">
                <input
                  className="h-9 flex-1 rounded-lg bg-white/5 px-3 font-mono text-xs text-fg outline-none placeholder:text-fg-3 focus:ring-1 focus:ring-accent/60"
                  value={s[k] ?? ''}
                  placeholder={tools ? `${t.auto}: ${tools[k]}` : ''}
                  onChange={(e) => setS({ ...s, [k]: e.target.value || null })}
                />
                <Btn
                  onClick={async () => {
                    const f = await pickFile(['exe']);
                    if (f) setS({ ...s, [k]: f });
                  }}
                >
                  <FolderOpen size={14} /> {t.browse}
                </Btn>
              </div>
            </div>
          ))}
          {tools && <div className="break-all font-mono text-[11px] text-fg-3">data: {tools.data_dir}</div>}
        </Section>

        <Section title={t.audioLabels}>
          <div className="grid grid-cols-2 gap-6">
            {games
              .filter((g) => g.installed)
              .map((g) => (
                <div key={g.id} className="flex flex-col gap-1.5">
                  <div className="text-xs text-fg-2">{g.title}</div>
                  {labelsFor(g.id, g.id === 'nexus_anima' ? [1, 2, 3, 4] : [0, 1, 2, 3])}
                </div>
              ))}
          </div>
        </Section>

        <Section title={t.watching}>
          <Toggle checked={s.auto_watch} onChange={(v) => setS({ ...s, auto_watch: v })} label={t.autoWatch} />
          <Toggle checked={s.prefetch_thumbs} onChange={(v) => setS({ ...s, prefetch_thumbs: v })} label={t.prefetch} />
          <Toggle checked={s.auto_music} onChange={(v) => setS({ ...s, auto_music: v })} label={t.autoMusic} />
          <label className="flex items-center gap-3 text-sm text-fg-2">
            {t.cacheLimit}
            <input
              type="number"
              min={1}
              max={200}
              className="h-8 w-20 rounded-lg bg-white/5 px-2 text-fg outline-none"
              value={s.cache_limit_gb}
              onChange={(e) => setS({ ...s, cache_limit_gb: Number(e.target.value) || 6 })}
            />
          </label>
          <div className="flex items-center gap-3 text-sm text-fg-2">
            {t.language}
            {(['th', 'en'] as const).map((l) => (
              <button
                key={l}
                onClick={() => setS({ ...s, language: l })}
                className={cn('rounded-lg px-3 py-1 text-xs', s.language === l ? 'bg-white text-black' : 'bg-hover text-fg-2')}
              >
                {l === 'th' ? 'ไทย' : 'English'}
              </button>
            ))}
          </div>
          <div className="flex gap-2">
            <Btn onClick={() => api.clearCache('thumbs').then(() => toast(t.clearThumbs))}>{t.clearThumbs}</Btn>
            <Btn onClick={() => api.clearCache('cache').then(() => toast(t.clearCache))}>{t.clearCache}</Btn>
          </div>
        </Section>

        <div className="sticky bottom-0 flex justify-end bg-gradient-to-t from-canvas via-canvas pb-2 pt-6">
          <button
            disabled={busy === 'save'}
            onClick={() => save()}
            className="flex items-center gap-2 rounded-lg bg-white px-5 py-2 text-sm font-medium text-black hover:bg-white/90 disabled:opacity-60"
          >
            {busy === 'save' && <Loader2 size={14} className="animate-spin" />}
            {t.save}
          </button>
        </div>
      </div>
    </div>
  );
}

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-3 rounded-2xl bg-card p-5">
      <h2 className="text-xs font-medium uppercase tracking-wider text-fg-3">{title}</h2>
      {children}
    </section>
  );
}

function Btn({ children, onClick, disabled }: { children: ReactNode; onClick: () => void; disabled?: boolean }) {
  return (
    <button
      disabled={disabled}
      onClick={onClick}
      className="flex h-9 shrink-0 items-center gap-1.5 rounded-lg bg-hover px-3 text-xs text-fg-2 hover:text-fg disabled:opacity-50"
    >
      {children}
    </button>
  );
}

function Toggle({ checked, onChange, label }: { checked: boolean; onChange: (v: boolean) => void; label: string }) {
  return (
    <label className="flex cursor-pointer items-center gap-3 text-sm text-fg-2">
      <button
        type="button"
        role="switch"
        aria-checked={checked}
        onClick={() => onChange(!checked)}
        className={cn('relative h-5 w-9 shrink-0 rounded-full p-0 transition-colors', checked ? 'bg-accent' : 'bg-white/15')}
      >
        <span
          className={cn(
            'absolute left-0.5 top-0.5 h-4 w-4 rounded-full bg-white shadow transition-transform',
            checked ? 'translate-x-4' : 'translate-x-0',
          )}
        />
      </button>
      {label}
    </label>
  );
}

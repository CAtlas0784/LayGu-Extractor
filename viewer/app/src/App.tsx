import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { CheckCheck, Clapperboard, Download, Eye, FolderOpen, Loader2, SquareCheck, RefreshCw, Search, Settings as SettingsIcon, Sparkles, X } from 'lucide-react';
import {
  api,
  compareVersions,
  on,
  type ExportProgress,
  formatBytes,
  formatTime,
  type MusicItem,
  type MusicList,
  type MusicProgress,
  type GameInfo,
  type GameSlug,
  type Item,
  type LibraryEvent,
  type Settings,
  type ThumbEvent,
} from '@/lib/api';
import { I18nProvider, useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';
import { Grid } from '@/components/Grid';
import { Player } from '@/components/Player';
import { Check, ExportDialog } from '@/components/ExportDialog';
import { SubtitleExport } from '@/components/SubtitleExport';
import { hasSubtitleSupport } from '@/components/Subtitles';
import { MusicView } from '@/components/MusicView';
import { SettingsView } from '@/components/SettingsView';

type Page = 'library' | 'settings';
type Tab = 'cutscenes' | 'music';
type Sort = 'newest' | 'name' | 'size';
interface Toast {
  id: number;
  msg: string;
  kind: 'ok' | 'bad' | 'info';
}

export default function App() {
  const [settings, setSettings] = useState<Settings | null>(null);
  useEffect(() => {
    api.getSettings().then(setSettings);
  }, []);
  if (!settings) return null;
  return (
    <I18nProvider lang={settings.language}>
      <Shell settings={settings} setSettings={setSettings} />
    </I18nProvider>
  );
}

function Shell({ settings, setSettings }: { settings: Settings; setSettings: (s: Settings) => void }) {
  const t = useT();
  const [page, setPage] = useState<Page>('library');
  const [games, setGames] = useState<GameInfo[]>([]);
  const [game, setGame] = useState<GameSlug>('hsr');
  const [items, setItems] = useState<Item[]>([]);
  const [scanning, setScanning] = useState(true);
  const [query, setQuery] = useState('');
  const [category, setCategory] = useState('all');
  const [version, setVersion] = useState('all');
  const [newOnly, setNewOnly] = useState(false);
  const [sort, setSort] = useState<Sort>('newest');
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [active, setActive] = useState<Item | null>(null);
  const [exportState, setExportState] = useState<ExportProgress | null>(null);
  const [exportList, setExportList] = useState<Item[] | null>(null);
  const [selectMode, setSelectMode] = useState(false);
  const [tab, setTab] = useState<Tab>('cutscenes');
  const [musicList, setMusicList] = useState<MusicList | null>(null);
  const [focusMusic, setFocusMusic] = useState<string | null>(null);
  const [startAt, setStartAt] = useState<number | undefined>(undefined);
  const [musicExport, setMusicExport] = useState<MusicItem[] | null>(null);
  const [musicFormat, setMusicFormat] = useState<'wav' | 'flac'>('flac');
  const [toasts, setToasts] = useState<Toast[]>([]);
  const lastClicked = useRef<string | null>(null);
  const gameRef = useRef(game);
  gameRef.current = game;
  const gamesRef = useRef(games);
  gamesRef.current = games;

  const toast = useCallback((msg: string, kind: Toast['kind'] = 'ok') => {
    const id = Date.now() + Math.random();
    setToasts((ts) => [...ts, { id, msg, kind }]);
    setTimeout(() => setToasts((ts) => ts.filter((x) => x.id !== id)), 6000);
  }, []);

  const refreshGames = useCallback(() => api.listGames().then(setGames), []);
  const refreshMusic = useCallback(
    (g: GameSlug) =>
      api.listMusic(g).then((m) => {
        if (gameRef.current === g) setMusicList(m);
      }),
    [],
  );
  const refreshItems = useCallback(
    (g: GameSlug) =>
      api.listItems(g).then((its) => {
        if (gameRef.current !== g) return;
        setItems(its);
        // the startup scan may finish before this view subscribed to its event
        if (its.length) setScanning(false);
      }),
    [],
  );

  // pick the first installed game once games are known
  useEffect(() => {
    if (games.length && !games.find((g) => g.id === game)?.installed) {
      const first = games.find((g) => g.installed);
      if (first) setGame(first.id);
    }
  }, [games, game]);

  useEffect(() => {
    setItems([]);
    setSelected(new Set());
    setCategory('all');
    setVersion('all');
    setMusicList(null);
    setFocusMusic(null);
    refreshItems(game);
    refreshMusic(game);
  }, [game, refreshItems, refreshMusic]);

  // backend events: library diffs (startup/watcher/manual) and thumbnails
  useEffect(() => {
    const subs = [
      on<LibraryEvent>('library-updated', (e) => {
        refreshGames();
        if (e.game === gameRef.current) refreshItems(e.game);
        setScanning(false);
        if (e.reason !== 'startup' && e.reason !== 'catalog' && (e.new || e.changed)) {
          const title = gamesRef.current.find((g) => g.id === e.game)?.title ?? e.game;
          toast(`${title}: ${t.updateToast(e.new, e.changed, e.version)}`, 'info');
        } else if (e.reason === 'startup' && e.version_changed && (e.new || e.changed)) {
          toast(t.updateToast(e.new, e.changed, e.version), 'info');
        }
      }),
      on<ThumbEvent>('thumb', (e) => {
        if (e.game !== gameRef.current) return;
        setItems((its) => {
          const i = its.findIndex((x) => x.rel === e.rel);
          if (i < 0) return its;
          const next = its.slice();
          next[i] = { ...its[i], thumb: e.path, thumb_failed: !e.path };
          return next;
        });
      }),
      on<MusicProgress>('music-progress', (p) => {
        if (p.game !== gameRef.current) return;
        setMusicList((m) => (m ? { ...m, busy: p.phase === 'done' ? null : p } : m));
      }),
      on<GameSlug>('music-updated', (g) => {
        if (g !== gameRef.current) return;
        refreshMusic(g);
        refreshItems(g);
      }),
      on<ExportProgress>('export-progress', (p) => {
        setExportState(p);
        if (p.finished) {
          if (p.failed.length) toast(`${t.export}: ${p.failed.length} ${t.failed} — ${p.failed[0]}`, 'bad');
        }
      }),
    ];
    refreshGames();
    return () => subs.forEach((p) => p.then((u) => u()));
  }, [refreshGames, refreshItems, refreshMusic, toast, t]);

  const current = games.find((g) => g.id === game);

  const categories = useMemo(() => Array.from(new Set(items.map((i) => i.category))).sort(), [items]);
  const versions = useMemo(
    () =>
      Array.from(new Set(items.map((i) => i.first_seen_version).filter((v): v is string => !!v))).sort((a, b) => compareVersions(b, a)),
    [items],
  );

  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    let out = items.filter(
      (i) =>
        (category === 'all' || i.category === category) &&
        (version === 'all' || i.first_seen_version === version) &&
        (!newOnly || i.is_new) &&
        (!q || i.stem.toLowerCase().includes(q) || i.name.toLowerCase().includes(q) || String(i.video_id ?? '').includes(q)),
    );
    out = out.slice();
    if (sort === 'name') out.sort((a, b) => a.stem.localeCompare(b.stem));
    else if (sort === 'size') out.sort((a, b) => b.size - a.size);
    else
      out.sort(
        (a, b) =>
          Number(b.is_new) - Number(a.is_new) ||
          compareVersions(b.first_seen_version ?? '0', a.first_seen_version ?? '0') ||
          a.stem.localeCompare(b.stem),
      );
    return out;
  }, [items, query, category, version, newOnly, sort]);

  const onVisible = useCallback((rels: string[]) => api.requestThumbs(gameRef.current, rels), []);

  const onToggle = useCallback(
    (item: Item, shift: boolean) => {
      setSelected((sel) => {
        const next = new Set(sel);
        if (shift && lastClicked.current) {
          const a = visible.findIndex((v) => v.rel === lastClicked.current);
          const b = visible.findIndex((v) => v.rel === item.rel);
          if (a >= 0 && b >= 0) {
            for (let i = Math.min(a, b); i <= Math.max(a, b); i++) next.add(visible[i].rel);
            return next;
          }
        }
        if (next.has(item.rel)) next.delete(item.rel);
        else next.add(item.rel);
        lastClicked.current = item.rel;
        return next;
      });
    },
    [visible],
  );

  const rescan = async () => {
    setScanning(true);
    try {
      await api.scan(game);
    } catch (e) {
      toast(String(e), 'bad');
    } finally {
      setScanning(false);
    }
  };

  // a selection belongs to one game's library
  useEffect(() => {
    setSelected(new Set());
    setSelectMode(false);
  }, [game]);

  const updateSettings = (next: Settings) => {
    setSettings(next);
    api.saveSettings(next);
  };

  const doExport = (list: Item[]) => setExportList(list);

  const startExport = async () => {
    if (!exportList || !settings.export_dir) return;
    const rels = exportList.map((i) => i.rel);
    setExportList(null);
    setSelected(new Set());
    setSelectMode(false);
    try {
      await api.exportItems(
        game,
        rels,
        settings.export_dir,
        settings.export_format,
        settings.export_skip_existing,
        settings.export_bgm_track,
        settings.export_music_files,
        hasSubtitleSupport(game) ? settings.export_subtitles : [],
        settings.export_srt,
      );
    } catch (e) {
      toast(String(e), 'bad');
    }
  };

  const selecting = selectMode || selected.size > 0;

  const trackMap = useMemo(() => new Map((musicList?.tracks ?? []).map((m) => [m.key, m])), [musicList]);

  const openCutscene = (rel: string, at: number) => {
    const it = items.find((i) => i.rel === rel);
    if (!it) return;
    setStartAt(at);
    setActive(it);
  };

  const openMusic = (key: string) => {
    setActive(null);
    setTab('music');
    setFocusMusic(null);
    // a fresh value each time so the list scrolls again
    setTimeout(() => setFocusMusic(key), 0);
  };

  const startMusicExport = async () => {
    if (!musicExport || !settings.export_dir) return;
    const keys = musicExport.map((m) => m.key);
    setMusicExport(null);
    try {
      await api.exportMusic(game, keys, settings.export_dir, musicFormat, settings.export_skip_existing);
    } catch (e) {
      toast(String(e), 'bad');
    }
  };

  const step = (d: number) => {
    if (!active) return;
    const i = visible.findIndex((v) => v.rel === active.rel);
    const n = visible[(i + d + visible.length) % visible.length];
    if (n) setActive(n);
  };

  return (
    <div className="flex h-full">
      {/* sidebar */}
      <nav className="flex w-60 shrink-0 flex-col gap-1 bg-chrome px-3 py-4">
        <div className="mb-6 flex items-baseline gap-2 px-2 pt-1" aria-label="Laygu Viewer">
          <ViewfinderMark className="h-[11px] w-[15px] shrink-0 self-center text-accent" />
          <span className="text-[17px] font-semibold leading-none tracking-[-0.02em] text-fg">laygu</span>
          <span className="text-[17px] font-light leading-none tracking-[-0.02em] text-fg-3">viewer</span>
        </div>
        <div className="px-2 pb-1 text-[11px] font-medium uppercase tracking-wider text-fg-3">{t.games}</div>
        {games.filter((g) => g.installed || g.id === game).map((g) => (
          <button
            key={g.id}
            disabled={!g.installed}
            onClick={() => {
              setGame(g.id);
              setPage('library');
            }}
            className={cn(
              'flex flex-col items-start rounded-lg px-3 py-2 text-left transition-colors',
              page === 'library' && game === g.id ? 'bg-hover text-fg' : 'text-fg-2 hover:bg-hover/60 hover:text-fg',
              !g.installed && 'cursor-not-allowed opacity-40',
            )}
          >
            <span className="flex w-full items-center gap-2 text-sm">
              {g.title.replace('Honkai: ', '')}
              {g.new_count > 0 && (
                <span className="ml-auto rounded-full bg-accent px-1.5 text-[10px] font-semibold text-black">{g.new_count}</span>
              )}
            </span>
            <span className="text-[11px] text-fg-3">
              {g.installed ? `v${g.version ?? '?'} · ${g.count} ${t.files}` : t.notInstalled}
            </span>
          </button>
        ))}
        <div className="mt-auto flex flex-col gap-1">
          {settings.auto_watch && (
            <div className="flex items-center gap-2 px-3 py-2 text-[11px] text-fg-3">
              <Eye size={13} className="text-ok" /> {t.watching}
            </div>
          )}
          <button
            onClick={() => setPage('settings')}
            className={cn(
              'flex items-center gap-2 rounded-lg px-3 py-2 text-sm transition-colors',
              page === 'settings' ? 'bg-hover text-fg' : 'text-fg-2 hover:bg-hover/60 hover:text-fg',
            )}
          >
            <SettingsIcon size={15} /> {t.settings}
          </button>
        </div>
      </nav>

      <main className="relative flex min-w-0 flex-1 flex-col">
        {page === 'settings' ? (
          <SettingsView
            game={game}
            games={games}
            settings={settings}
            onSaved={(s) => {
              setSettings(s);
              refreshGames();
            }}
            toast={toast}
          />
        ) : (
          <>
            {/* toolbar */}
            <header className="flex flex-col gap-3 px-5 pb-3 pt-4">
              <div className="flex items-center gap-3">
                <h1 className="text-xl font-semibold">{current?.title ?? t.library}</h1>
                {current?.version && <span className="rounded-md bg-hover px-2 py-0.5 font-mono text-xs text-fg-2">v{current.version}</span>}
                {tab === 'cutscenes' && (
                  <span className="text-sm text-fg-3">
                    {visible.length} / {items.length} {t.files}
                  </span>
                )}
                <button
                  onClick={rescan}
                  disabled={scanning}
                  className="ml-auto flex items-center gap-1.5 rounded-lg bg-hover px-3 py-1.5 text-xs text-fg-2 hover:text-fg disabled:opacity-60"
                >
                  {scanning ? <Loader2 size={14} className="animate-spin" /> : <RefreshCw size={14} />}
                  {scanning ? t.scanning : t.rescan}
                </button>
              </div>
              <nav className="-mb-1 flex gap-5 border-b border-white/[0.06] text-sm">
                {(
                  [
                    ['cutscenes', t.tabCutscenes, items.length],
                    ['music', t.tabMusic, musicList?.tracks.length],
                  ] as const
                ).map(([k, label, n]) => (
                  <button
                    key={k}
                    onClick={() => setTab(k)}
                    className={cn(
                      '-mb-px flex items-center gap-1.5 border-b-2 pb-2 transition-colors',
                      tab === k ? 'border-accent text-fg' : 'border-transparent text-fg-3 hover:text-fg-2',
                    )}
                  >
                    {label}
                    {n != null && <span className="text-xs tabular-nums text-fg-3">{n}</span>}
                  </button>
                ))}
              </nav>
              {tab === 'cutscenes' && (
              <div className="flex flex-wrap items-center gap-2">
                <div className="relative w-72">
                  <Search size={14} className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-fg-3" />
                  <input
                    value={query}
                    onChange={(e) => setQuery(e.target.value)}
                    placeholder={t.search}
                    className="h-9 w-full rounded-lg bg-white/5 pl-9 pr-8 text-sm outline-none placeholder:text-fg-3 focus:ring-1 focus:ring-accent/60"
                  />
                  {query && (
                    <button onClick={() => setQuery('')} className="absolute right-2 top-1/2 -translate-y-1/2 text-fg-3 hover:text-fg">
                      <X size={14} />
                    </button>
                  )}
                </div>
                <button
                  onClick={() => setNewOnly(!newOnly)}
                  className={cn(
                    'flex h-9 items-center gap-1.5 rounded-lg px-3 text-xs transition-colors',
                    newOnly ? 'bg-accent text-black' : 'bg-white/5 text-fg-2 hover:text-fg',
                  )}
                >
                  <Sparkles size={13} /> {t.newOnly}
                </button>
                <Select value={category} onChange={setCategory} options={[['all', t.all], ...categories.map((c) => [c, c] as [string, string])]} />
                <Select value={version} onChange={setVersion} options={[['all', t.allVersions], ...versions.map((v) => [v, `v${v}`] as [string, string])]} />
                <Select
                  value={sort}
                  onChange={(v) => setSort(v as Sort)}
                  options={[
                    ['newest', t.sortNewest],
                    ['name', t.sortName],
                    ['size', t.sortSize],
                  ]}
                />
                <div className="ml-auto flex items-center gap-2">
                  {selecting && (
                    <>
                      <span className="text-xs tabular-nums text-fg-2">
                        {selected.size} {t.selected}
                      </span>
                      <button
                        onClick={() => setSelected(new Set(visible.map((i) => i.rel)))}
                        className="flex items-center gap-1.5 rounded-lg bg-white/5 px-3 py-1.5 text-xs text-fg-2 hover:text-fg"
                      >
                        <CheckCheck size={13} /> {t.selectAll}
                      </button>
                      <button
                        onClick={() => setSelected(new Set(visible.filter((i) => i.is_new).map((i) => i.rel)))}
                        className="flex items-center gap-1.5 rounded-lg bg-white/5 px-3 py-1.5 text-xs text-fg-2 hover:text-fg"
                      >
                        <Sparkles size={13} /> {t.selectNew}
                      </button>
                      {selected.size > 0 && (
                        <button
                          onClick={() => doExport(items.filter((i) => selected.has(i.rel)))}
                          className="flex items-center gap-1.5 rounded-lg bg-white px-3 py-1.5 text-xs font-medium text-black hover:bg-white/90"
                        >
                          <Download size={13} /> {t.exportSelected}
                        </button>
                      )}
                    </>
                  )}
                  <button
                    onClick={() => {
                      if (selecting) {
                        setSelected(new Set());
                        setSelectMode(false);
                      } else setSelectMode(true);
                    }}
                    title={t.selectHint}
                    className={cn(
                      'flex h-9 items-center gap-1.5 rounded-lg px-3 text-xs transition-colors',
                      selecting ? 'bg-hover text-fg' : 'bg-white/5 text-fg-2 hover:text-fg',
                    )}
                  >
                    {selecting ? <X size={13} /> : <SquareCheck size={13} />} {selecting ? t.cancel : t.selectMode}
                  </button>
                </div>
              </div>
              )}
            </header>

            {tab === 'music' ? (
              <MusicView
                game={game}
                list={musicList}
                focusKey={focusMusic}
                onOpenCutscene={openCutscene}
                onExport={setMusicExport}
                onChanged={() => refreshMusic(game)}
              />
            ) : (
            <div className="min-h-0 flex-1">
              {visible.length === 0 && !scanning ? (
                <div className="flex h-full flex-col items-center justify-center gap-2 text-fg-3">
                  <Clapperboard size={36} />
                  <div className="text-base text-fg-2">{t.emptyTitle}</div>
                  <div className="text-sm">{t.emptyBody}</div>
                </div>
              ) : (
                <Grid
                  items={visible}
                  selected={selected}
                  selectMode={selecting}
                  activeRel={active?.rel ?? null}
                  onOpen={(it) => {
                    setStartAt(undefined);
                    setActive(it);
                  }}
                  onToggle={onToggle}
                  onVisible={onVisible}
                />
              )}
            </div>
            )}
          </>
        )}

        {exportState && (
          <div className="absolute bottom-4 left-1/2 z-30 flex w-[420px] -translate-x-1/2 flex-col gap-2 rounded-xl bg-card p-4 shadow-2xl">
            <div className="flex items-center gap-2 text-sm">
              {!exportState.finished && <Loader2 size={14} className="animate-spin" />}
              <span>
                {t.exporting} {exportState.done}/{exportState.total}
              </span>
              {!exportState.finished && (
                <button onClick={() => api.cancelJob(exportState.job)} className="ml-auto text-xs text-fg-3 hover:text-bad">
                  {t.cancel}
                </button>
              )}
            </div>
            <div className="h-1.5 overflow-hidden rounded-full bg-white/10">
              <div className="h-full bg-accent transition-[width]" style={{ width: `${(exportState.done / Math.max(1, exportState.total)) * 100}%` }} />
            </div>
            {exportState.current && <div className="truncate font-mono text-[11px] text-fg-3">{exportState.current}</div>}
            {exportState.finished && (
              <div className="flex items-center gap-2 text-xs text-fg-2">
                <span>
                  {exportState.ok} {t.done}
                  {exportState.skipped > 0 && ` · ${exportState.skipped} ${t.skipped}`}
                  {exportState.failed.length > 0 && <span className="text-bad"> · {exportState.failed.length} {t.failed}</span>}
                </span>
                <button
                  onClick={() => api.reveal(exportState.out_dir)}
                  className="ml-auto flex items-center gap-1.5 rounded-lg bg-hover px-2.5 py-1 hover:text-fg"
                >
                  <FolderOpen size={13} /> {t.openFolder}
                </button>
                <button onClick={() => setExportState(null)} className="rounded-lg p-1 text-fg-3 hover:text-fg" aria-label={t.close}>
                  <X size={14} />
                </button>
              </div>
            )}
          </div>
        )}

        {exportList && (
          <ExportDialog
            names={exportList.map((i) => i.stem)}
            summary={`${exportList.length} ${t.exportCount} · ${t.size} ${formatBytes(exportList.reduce((n, i) => n + i.size, 0))}`}
            formats={['mp4', 'mkv'] as const}
            format={settings.export_format}
            onFormat={(f) => updateSettings({ ...settings, export_format: f })}
            settings={settings}
            onChange={updateSettings}
            onStart={startExport}
            onClose={() => setExportList(null)}
            extra={
              <>
                {hasSubtitleSupport(game) && <SubtitleExport game={game} settings={settings} onChange={updateSettings} />}
                {exportList.some((i) => i.music.length > 0) && (
                  <>
                    <Check
                      checked={settings.export_bgm_track}
                      onChange={(v) => updateSettings({ ...settings, export_bgm_track: v })}
                      label={t.exportBgm}
                      hint={`${t.exportBgmHint} (${exportList.filter((i) => i.music.length > 0).length}/${exportList.length})`}
                    />
                    <Check
                      checked={settings.export_music_files}
                      onChange={(v) => updateSettings({ ...settings, export_music_files: v })}
                      label={t.exportMusicFiles}
                      hint={t.exportMusicFilesHint}
                    />
                  </>
                )}
              </>
            }
          />
        )}

        {musicExport && (
          <ExportDialog
            names={musicExport.map((m) => m.label ?? `${m.pck.replace(/\.pck$/i, '')}_${m.id}`)}
            summary={`${musicExport.length} ${t.exportCount} · ${formatTime(musicExport.reduce((n, m) => n + m.seconds, 0))}`}
            formats={['flac', 'wav'] as const}
            format={musicFormat}
            onFormat={setMusicFormat}
            settings={settings}
            onChange={updateSettings}
            onStart={startMusicExport}
            onClose={() => setMusicExport(null)}
          />
        )}

        <div className="pointer-events-none absolute right-4 top-4 z-50 flex w-96 flex-col gap-2">
          {toasts.map((x) => (
            <div
              key={x.id}
              className={cn(
                'pointer-events-auto rounded-xl px-4 py-3 text-sm shadow-xl',
                x.kind === 'bad' ? 'bg-bad/90 text-white' : x.kind === 'info' ? 'bg-accent text-black' : 'bg-card text-fg',
              )}
            >
              {x.msg}
            </div>
          ))}
        </div>
      </main>

      {active && (
        <Player
          game={game}
          item={active}
          preferredChannel={settings.preferred_audio[game] ?? null}
          onPreferChannel={(ch) => updateSettings({ ...settings, preferred_audio: { ...settings.preferred_audio, [game]: ch } })}
          onClose={() => setActive(null)}
          onExport={doExport}
          startAt={startAt}
          tracks={trackMap}
          onOpenMusic={openMusic}
          onPrev={() => step(-1)}
          onNext={() => step(1)}
        />
      )}
    </div>
  );
}

/** Viewfinder corners framing a 16:9 shot — same mark as the app icon. */
function ViewfinderMark({ className }: { className?: string }) {
  return (
    <svg viewBox="0 0 30 22" className={className} fill="currentColor" aria-hidden="true">
      <path d="M0 0h8v3H3v5H0zM22 0h8v8h-3V3h-5zM0 14h3v5h5v3H0zM27 14h3v8h-8v-3h5z" />
      <rect x="10" y="8" width="10" height="6" />
    </svg>
  );
}

function Select({ value, onChange, options }: { value: string; onChange: (v: string) => void; options: [string, string][] }) {
  return (
    <select
      value={value}
      onChange={(e) => onChange(e.target.value)}
      className="h-9 rounded-lg bg-white/5 px-3 text-xs text-fg-2 outline-none focus:ring-1 focus:ring-accent/60 [&>option]:bg-card"
    >
      {options.map(([v, l]) => (
        <option key={v} value={v}>
          {l}
        </option>
      ))}
    </select>
  );
}

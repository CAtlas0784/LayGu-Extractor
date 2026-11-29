import { memo, useEffect, useMemo, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { Check, Clapperboard, Download, Loader2, Music2, Pause, Pencil, Play, RefreshCw, Search, SquareCheck, X } from 'lucide-react';
import { api, fileUrl, formatTime, prettyWwise, trackTitle, type GameSlug, type MusicItem, type MusicList } from '@/lib/api';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';

const ROW_H = 56;

interface MusicViewProps {
  game: GameSlug;
  list: MusicList | null;
  /** Track to select and scroll to (e.g. opened from a cutscene). */
  focusKey: string | null;
  onOpenCutscene: (rel: string, at: number) => void;
  onExport: (tracks: MusicItem[]) => void;
  onChanged: () => void;
}

export function MusicView({ game, list, focusKey, onOpenCutscene, onExport, onChanged }: MusicViewProps) {
  const t = useT();
  const [query, setQuery] = useState('');
  const [usedOnly, setUsedOnly] = useState(false);
  const [current, setCurrent] = useState<string | null>(null);
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const [selectMode, setSelectMode] = useState(false);
  const parentRef = useRef<HTMLDivElement>(null);

  const tracks = list?.tracks ?? [];
  const visible = useMemo(() => {
    const q = query.trim().toLowerCase();
    return tracks
      .filter((m) => !usedOnly || m.used_in.length > 0)
      .filter(
        (m) =>
          !q ||
          trackTitle(m).toLowerCase().includes(q) ||
          String(m.id).includes(q) ||
          m.states.some((s) => s.toLowerCase().includes(q) || prettyWwise(s).toLowerCase().includes(q)) ||
          m.used_in.some((u) => u.name.toLowerCase().includes(q) || u.rel.toLowerCase().includes(q)),
      )
      .sort((a, b) => b.used_in.length - a.used_in.length || a.pck.localeCompare(b.pck, undefined, { numeric: true }) || a.id - b.id);
  }, [tracks, query, usedOnly]);

  useEffect(() => {
    setSelected(new Set());
    setSelectMode(false);
    setCurrent(null);
  }, [game]);

  const virtualizer = useVirtualizer({ count: visible.length, getScrollElement: () => parentRef.current, estimateSize: () => ROW_H, overscan: 8 });

  // jump to a track requested from a cutscene
  useEffect(() => {
    if (!focusKey) return;
    setQuery('');
    setUsedOnly(false);
    setCurrent(focusKey);
  }, [focusKey]);
  useEffect(() => {
    if (!focusKey) return;
    const i = visible.findIndex((m) => m.key === focusKey);
    if (i >= 0) virtualizer.scrollToIndex(i, { align: 'center' });
  }, [focusKey, visible, virtualizer]);

  const active = tracks.find((m) => m.key === current) ?? null;
  const used = tracks.filter((m) => m.used_in.length > 0).length;
  const selecting = selectMode || selected.size > 0;
  const busy = list?.busy;

  const toggle = (key: string) =>
    setSelected((s) => {
      const n = new Set(s);
      if (n.has(key)) n.delete(key);
      else n.add(key);
      return n;
    });

  if (list && tracks.length === 0) {
    return (
      <div className="flex flex-1 flex-col items-center justify-center gap-2 text-fg-3">
        <Music2 size={36} />
        <div className="text-sm">{t.noTracks}</div>
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col">
      <div className="flex flex-wrap items-center gap-2 px-5 pb-3">
        <div className="relative w-72">
          <Search size={14} className="pointer-events-none absolute left-3 top-1/2 -translate-y-1/2 text-fg-3" />
          <input
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t.musicSearch}
            className="h-9 w-full rounded-lg bg-white/5 pl-9 pr-8 text-sm outline-none placeholder:text-fg-3 focus:ring-1 focus:ring-accent/60"
          />
          {query && (
            <button onClick={() => setQuery('')} className="absolute right-2 top-1/2 -translate-y-1/2 text-fg-3 hover:text-fg">
              <X size={14} />
            </button>
          )}
        </div>
        <button
          onClick={() => setUsedOnly(!usedOnly)}
          className={cn('flex h-9 items-center gap-1.5 rounded-lg px-3 text-xs transition-colors', usedOnly ? 'bg-accent text-black' : 'bg-white/5 text-fg-2 hover:text-fg')}
        >
          <Clapperboard size={13} /> {t.usedOnly} <span className="tabular-nums opacity-70">{used}</span>
        </button>
        <AnalysisStatus list={list} onAnalyze={() => api.analyzeMusic(game)} />
        <div className="ml-auto flex items-center gap-2">
          {selecting && (
            <>
              <span className="text-xs tabular-nums text-fg-2">
                {selected.size} {t.selected}
              </span>
              <button
                onClick={() => setSelected(new Set(visible.map((m) => m.key)))}
                className="rounded-lg bg-white/5 px-3 py-1.5 text-xs text-fg-2 hover:text-fg"
              >
                {t.selectAll}
              </button>
              {selected.size > 0 && (
                <button
                  onClick={() => onExport(tracks.filter((m) => selected.has(m.key)))}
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
            className={cn('flex h-9 items-center gap-1.5 rounded-lg px-3 text-xs transition-colors', selecting ? 'bg-hover text-fg' : 'bg-white/5 text-fg-2 hover:text-fg')}
          >
            {selecting ? <X size={13} /> : <SquareCheck size={13} />} {selecting ? t.cancel : t.selectMode}
          </button>
        </div>
      </div>
      {busy && busy.total > 0 && (
        <div className="mx-5 mb-2 h-0.5 overflow-hidden rounded-full bg-white/10">
          <div className="h-full bg-accent transition-[width]" style={{ width: `${(busy.done / busy.total) * 100}%` }} />
        </div>
      )}

      <div className="flex min-h-0 flex-1 gap-4 px-5 pb-4">
        <div ref={parentRef} className="min-w-0 flex-1 overflow-y-auto rounded-xl bg-card/40">
          {!list ? (
            <div className="flex h-full items-center justify-center text-fg-3">
              <Loader2 className="animate-spin" size={22} />
            </div>
          ) : (
            <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
              {virtualizer.getVirtualItems().map((v) => {
                const m = visible[v.index];
                return (
                  <div key={m.key} style={{ position: 'absolute', top: 0, left: 0, right: 0, height: ROW_H, transform: `translateY(${v.start}px)` }}>
                    <Row
                      m={m}
                      active={m.key === current}
                      selecting={selecting}
                      selected={selected.has(m.key)}
                      onClick={(shift) => (selecting || shift ? toggle(m.key) : setCurrent(m.key))}
                    />
                  </div>
                );
              })}
            </div>
          )}
        </div>
        <aside className="flex w-80 shrink-0 flex-col overflow-y-auto rounded-xl bg-card/60 p-4">
          {active ? (
            <Detail key={active.key} game={game} m={active} onOpenCutscene={onOpenCutscene} onChanged={onChanged} />
          ) : (
            <div className="m-auto max-w-56 text-center text-xs leading-relaxed text-fg-3">
              <Music2 size={28} className="mx-auto mb-3 text-fg-3/70" />
              {t.musicHint}
            </div>
          )}
        </aside>
      </div>
    </div>
  );
}

function AnalysisStatus({ list, onAnalyze }: { list: MusicList | null; onAnalyze: () => void }) {
  const t = useT();
  if (!list) return null;
  const b = list.busy;
  if (b) {
    const label = b.phase === 'index' ? t.analyzeIndex : t.analyzeMatch;
    return (
      <span className="flex items-center gap-1.5 text-xs text-fg-2">
        <Loader2 size={13} className="animate-spin text-accent" />
        {label}
        {b.total > 0 && (
          <span className="tabular-nums text-fg-3">
            {b.done}/{b.total}
          </span>
        )}
      </span>
    );
  }
  return (
    <span className="flex items-center gap-2 text-xs text-fg-3">
      <span className="tabular-nums">
        {t.analyzedOf} {list.analyzed}/{list.cutscenes} {t.cutscenesCount}
      </span>
      <button onClick={onAnalyze} title={t.analyzeNow} className="rounded-md p-1 hover:bg-hover hover:text-fg">
        <RefreshCw size={12} />
      </button>
    </span>
  );
}

const Row = memo(function Row({
  m,
  active,
  selecting,
  selected,
  onClick,
}: {
  m: MusicItem;
  active: boolean;
  selecting: boolean;
  selected: boolean;
  onClick: (shift: boolean) => void;
}) {
  const t = useT();
  return (
    <button
      onClick={(e) => onClick(e.shiftKey || e.ctrlKey)}
      className={cn(
        'flex h-full w-full items-center gap-3 border-b border-white/[0.04] px-4 text-left transition-colors',
        active ? 'bg-hover' : 'hover:bg-hover/50',
      )}
    >
      {selecting ? (
        <span
          className={cn(
            'flex h-5 w-5 shrink-0 items-center justify-center rounded-md border',
            selected ? 'border-accent bg-accent text-black' : 'border-white/30',
          )}
        >
          {selected && <Check size={13} strokeWidth={3} />}
        </span>
      ) : (
        <Music2 size={16} className={cn('shrink-0', m.used_in.length ? 'text-accent' : 'text-fg-3')} />
      )}
      <span className="min-w-0 flex-1">
        <span className={cn('block truncate text-sm', m.label || m.name ? 'text-fg' : 'text-fg-2')}>{trackTitle(m)}</span>
        <span className="block truncate font-mono text-[11px] text-fg-3">
          {m.pck.replace(/\.pck$/i, '')} · {m.id}
        </span>
      </span>
      {m.used_in.length > 0 && (
        <span className="max-w-[40%] truncate text-xs text-fg-2" title={m.used_in.map((u) => u.name).join('\n')}>
          {t.usedIn} {m.used_in[0].name}
          {m.used_in.length > 1 && <span className="text-fg-3"> +{m.used_in.length - 1}</span>}
        </span>
      )}
      <span className="w-12 shrink-0 text-right font-mono text-xs tabular-nums text-fg-3">{formatTime(m.seconds)}</span>
    </button>
  );
});

function Detail({
  game,
  m,
  onOpenCutscene,
  onChanged,
}: {
  game: GameSlug;
  m: MusicItem;
  onOpenCutscene: (rel: string, at: number) => void;
  onChanged: () => void;
}) {
  const t = useT();
  const [src, setSrc] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [playing, setPlaying] = useState(false);
  const [editing, setEditing] = useState(false);
  const [name, setName] = useState(m.label ?? '');
  const audio = useRef<HTMLAudioElement>(null);
  const pendingSeek = useRef<number | null>(null);

  const play = async (from?: number) => {
    if (from !== undefined) pendingSeek.current = from;
    if (src) {
      if (from !== undefined && audio.current) audio.current.currentTime = from;
      audio.current?.play();
      return;
    }
    setLoading(true);
    setError(null);
    try {
      setSrc(await api.prepareMusic(game, m.key));
    } catch (e) {
      setError(String(e));
    } finally {
      setLoading(false);
    }
  };

  const saveName = async () => {
    setEditing(false);
    if ((m.label ?? '') === name.trim()) return;
    await api.setMusicLabel(game, m.key, name);
    onChanged();
  };

  return (
    <div className="flex flex-col gap-4">
      <div>
        {editing ? (
          <input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            onBlur={saveName}
            onKeyDown={(e) => {
              if (e.key === 'Enter') saveName();
              if (e.key === 'Escape') {
                setName(m.label ?? '');
                setEditing(false);
              }
            }}
            placeholder={m.name ? prettyWwise(m.name) : `BGM ${m.id}`}
            className="w-full rounded-md bg-white/5 px-2 py-1 text-base outline-none ring-1 ring-accent/60"
          />
        ) : (
          <button onClick={() => setEditing(true)} className="group flex w-full items-center gap-2 text-left" title={t.rename}>
            <span className="min-w-0 truncate text-base font-medium">{trackTitle(m)}</span>
            <Pencil size={13} className="shrink-0 text-fg-3 opacity-0 transition-opacity group-hover:opacity-100" />
          </button>
        )}
        <div className="mt-0.5 font-mono text-[11px] text-fg-3">
          {m.pck} · {m.id}
        </div>
        <div className="mt-0.5 text-[11px] text-fg-3">
          {formatTime(m.seconds)} · {m.channels === 1 ? 'mono' : 'stereo'}
        </div>
      </div>

      {m.states.length > 0 && (
        <section>
          <h3 className="mb-1.5 text-xs font-medium uppercase tracking-wider text-fg-3">{t.gameNames}</h3>
          <ul className="flex flex-col gap-0.5 font-mono text-[11px] text-fg-2">
            {m.states.map((s) => (
              <li key={s} className={cn('truncate', s === m.name && 'text-fg')} title={s}>
                {s}
              </li>
            ))}
            {m.events.map((s) => (
              <li key={s} className="truncate text-fg-3" title={s}>
                {s}
              </li>
            ))}
          </ul>
        </section>
      )}

      {src ? (
        <audio
          ref={audio}
          src={fileUrl(src)}
          controls
          autoPlay
          onLoadedMetadata={(e) => {
            if (pendingSeek.current != null) e.currentTarget.currentTime = pendingSeek.current;
            pendingSeek.current = null;
          }}
          onPlay={() => setPlaying(true)}
          onPause={() => setPlaying(false)}
          className="w-full"
        />
      ) : (
        <button
          onClick={() => play()}
          disabled={loading}
          className="flex items-center justify-center gap-2 rounded-lg bg-white py-2 text-sm font-medium text-black hover:bg-white/90 disabled:opacity-60"
        >
          {loading ? <Loader2 size={15} className="animate-spin" /> : playing ? <Pause size={15} /> : <Play size={15} />} {t.play}
        </button>
      )}
      {error && <div className="break-all text-xs text-bad">{error}</div>}

      <section>
        <h3 className="mb-2 text-xs font-medium uppercase tracking-wider text-fg-3">
          {t.usedIn} {m.used_in.length > 0 && <span className="tabular-nums">({m.used_in.length})</span>}
        </h3>
        {m.used_in.length === 0 ? (
          <div className="text-xs text-fg-3">{t.notUsed}</div>
        ) : (
          <ul className="flex flex-col gap-1">
            {m.used_in.map((u) => (
              <li key={u.rel} className={cn('rounded-lg px-3 py-2', u.possible ? 'border border-dashed border-white/10' : 'bg-white/[0.03]')}>
                <button
                  onClick={() => {
                    audio.current?.pause();
                    onOpenCutscene(u.rel, u.at);
                  }}
                  className="block w-full truncate text-left text-sm hover:text-accent" title={u.rel}>
                  {u.name}
                </button>
                <div className="mt-0.5 flex items-center gap-2 text-[11px] text-fg-3">
                  {u.possible ? (
                    <span title={t.possibleMusicHint}>{t.possibleMusic}</span>
                  ) : (
                    <span className="tabular-nums">
                      {formatTime(u.at)}–{formatTime(u.until)}
                    </span>
                  )}
                  <span>·</span>
                  <button onClick={() => play(u.track_at)} className="hover:text-fg">
                    {t.trackAt} {formatTime(u.track_at)}
                  </button>
                </div>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}

import { memo, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { useVirtualizer } from '@tanstack/react-virtual';
import { Check, KeyRound, Lock, Sparkles, RefreshCw, Volume2 } from 'lucide-react';
import { api, fileUrl, type Item } from '@/lib/api';
import { useT } from '@/lib/i18n';
import { cn } from '@/lib/utils';

const MIN_CARD = 264;
const GAP = 14;
const CAPTION_H = 58;

interface GridProps {
  items: Item[];
  selected: Set<string>;
  /** Clicks toggle selection instead of opening the player. */
  selectMode: boolean;
  activeRel: string | null;
  onOpen: (item: Item) => void;
  onToggle: (item: Item, shift: boolean) => void;
  onVisible: (rels: string[]) => void;
}

/**
 * Row-virtualized card grid: only the rows on screen (plus overscan) exist
 * in the DOM, so scrolling 1,000+ cutscenes stays at display refresh rate.
 */
export function Grid({ items, selected, selectMode, activeRel, onOpen, onToggle, onVisible }: GridProps) {
  const parentRef = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(1000);

  useLayoutEffect(() => {
    const el = parentRef.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setWidth(el.clientWidth));
    ro.observe(el);
    setWidth(el.clientWidth);
    return () => ro.disconnect();
  }, []);

  const inner = Math.max(300, width - 2 * 20);
  const cols = Math.max(1, Math.floor((inner + GAP) / (MIN_CARD + GAP)));
  const cardW = (inner - GAP * (cols - 1)) / cols;
  const rowH = Math.round((cardW * 9) / 16 + CAPTION_H + GAP);
  const rowCount = Math.ceil(items.length / cols);

  const virtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => parentRef.current,
    estimateSize: () => rowH,
    overscan: 3,
  });

  useEffect(() => {
    virtualizer.measure();
  }, [rowH, virtualizer]);

  const vrows = virtualizer.getVirtualItems();
  const first = vrows[0]?.index ?? 0;
  const last = vrows[vrows.length - 1]?.index ?? -1;

  // ask the backend for thumbnails of what is on screen (debounced)
  useEffect(() => {
    const t = setTimeout(() => {
      const rels: string[] = [];
      for (let r = first; r <= last; r++) {
        for (let c = 0; c < cols; c++) {
          const it = items[r * cols + c];
          if (it && !it.thumb && !it.thumb_failed) rels.push(it.rel);
        }
      }
      if (rels.length) onVisible(rels);
    }, 120);
    return () => clearTimeout(t);
  }, [first, last, cols, items, onVisible]);

  return (
    <div ref={parentRef} className="h-full overflow-y-auto px-5 pb-6 pt-1" style={{ contain: 'strict' }}>
      <div style={{ height: virtualizer.getTotalSize(), position: 'relative' }}>
        {vrows.map((vr) => (
          <div
            key={vr.key}
            className="absolute left-0 right-0 flex"
            style={{ transform: `translateY(${vr.start}px)`, height: rowH - GAP, gap: GAP }}
          >
            {Array.from({ length: cols }, (_, c) => {
              const it = items[vr.index * cols + c];
              return it ? (
                <Card
                  key={it.rel}
                  item={it}
                  width={cardW}
                  selected={selected.has(it.rel)}
                  active={activeRel === it.rel}
                  anySelected={selectMode}
                  onOpen={onOpen}
                  onToggle={onToggle}
                />
              ) : (
                <div key={c} style={{ width: cardW }} />
              );
            })}
          </div>
        ))}
      </div>
    </div>
  );
}

interface CardProps {
  item: Item;
  width: number;
  selected: boolean;
  active: boolean;
  anySelected: boolean;
  onOpen: (item: Item) => void;
  onToggle: (item: Item, shift: boolean) => void;
}

const Card = memo(function Card({ item, width, selected, active, anySelected, onOpen, onToggle }: CardProps) {
  const t = useT();
  const [loaded, setLoaded] = useState(false);
  const thumbH = (width * 9) / 16;
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={(e) => (e.ctrlKey || e.shiftKey || anySelected ? onToggle(item, e.shiftKey) : onOpen(item))}
      onKeyDown={(e) => e.key === 'Enter' && onOpen(item)}
      className={cn(
        'group relative flex shrink-0 cursor-pointer flex-col overflow-hidden rounded-xl bg-card outline-none transition-[box-shadow,transform] duration-150',
        'hover:-translate-y-0.5 hover:shadow-[0_10px_30px_-12px_rgba(0,0,0,0.8)] focus-visible:ring-2 focus-visible:ring-accent/70',
        selected && 'ring-2 ring-accent',
        active && !selected && 'ring-1 ring-white/30',
      )}
      style={{ width }}
    >
      <div className="relative overflow-hidden bg-well" style={{ height: thumbH }}>
        {item.thumb ? (
          <img
            src={fileUrl(item.thumb, item.mtime)}
            alt=""
            draggable={false}
            decoding="async"
            data-loaded={loaded}
            onLoad={() => setLoaded(true)}
            onError={(e) => api.log(`thumbnail failed to load: ${(e.currentTarget as HTMLImageElement).src}`)}
            className="thumb-img h-full w-full object-cover"
          />
        ) : item.thumb_failed ? (
          <div className="flex h-full items-center justify-center text-fg-3">
            {item.key_status === 'missing_key' ? <Lock size={22} /> : <RefreshCw size={20} />}
          </div>
        ) : (
          <div className="skeleton h-full w-full" />
        )}

        <div className="pointer-events-none absolute inset-x-0 top-0 flex items-start justify-between p-2">
          <div className="flex gap-1">
            {item.is_new && (
              <span className="flex items-center gap-1 rounded-md bg-accent px-1.5 py-0.5 text-[10px] font-semibold tracking-wide text-black">
                <Sparkles size={10} />
                {item.changed_version && item.changed_version !== item.first_seen_version ? t.changedBadge : t.newBadge}
              </span>
            )}
            {item.key_status === 'missing_key' && (
              <span className="flex items-center gap-1 rounded-md bg-bad/90 px-1.5 py-0.5 text-[10px] font-medium text-white">
                <KeyRound size={10} />
                {t.missingKey}
              </span>
            )}
          </div>
          <button
            type="button"
            aria-label="select"
            onClick={(e) => {
              e.stopPropagation();
              onToggle(item, e.shiftKey);
            }}
            className={cn(
              'pointer-events-auto flex h-5 w-5 items-center justify-center rounded-md border transition-opacity',
              selected
                ? 'border-accent bg-accent text-black opacity-100'
                : cn('border-white/40 bg-black/40', anySelected ? 'opacity-100' : 'opacity-0 group-hover:opacity-100'),
            )}
          >
            {selected && <Check size={13} strokeWidth={3} />}
          </button>
        </div>

        {item.first_seen_version && (
          <span className="absolute bottom-2 right-2 rounded-md bg-black/60 px-1.5 py-0.5 font-mono text-[10px] text-fg-2 backdrop-blur-sm">
            {item.first_seen_version}
          </span>
        )}
      </div>
      <div className="flex min-w-0 flex-1 flex-col justify-center gap-0.5 px-3">
        <div className="truncate text-[13px] font-medium text-fg" title={item.stem}>
          {item.name}
        </div>
        <div className="flex items-center gap-2 truncate text-[11px] text-fg-3">
          <span>{item.category}</span>
          {item.audio.length > 0 && (
            <span className="flex items-center gap-0.5">
              · <Volume2 size={11} /> {item.audio.length}
            </span>
          )}
          <span className="ml-auto font-mono">{(item.size / 1048576).toFixed(0)} MB</span>
        </div>
      </div>
    </div>
  );
});

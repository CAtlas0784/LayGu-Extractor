import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

export type GameSlug = 'hsr' | 'genshin' | 'zzz' | 'nexus_anima' | 'hi3' | 'petit_planet';
export type KeyStatus = 'plain' | 'legacy' | 'aes' | 'missing_key';

export interface GameInfo {
  id: GameSlug;
  title: string;
  installed: boolean;
  root: string | null;
  version: string | null;
  video_dirs: string[];
  count: number;
  new_count: number;
  last_new: number;
  last_changed: number;
  version_changed: boolean;
}

export interface AudioChannel {
  channel: number;
  lang: string;
  title: string;
}

export interface Item {
  rel: string;
  stem: string;
  name: string;
  category: string;
  chapter: string | null;
  size: number;
  mtime: number;
  first_seen_version: string | null;
  changed_version: string | null;
  baseline: boolean;
  is_new: boolean;
  encryption: string;
  key_status: KeyStatus;
  key_source: string;
  codec: string | null;
  audio: AudioChannel[];
  video_id: number | null;
  caption: string | null;
  thumb: string | null;
  thumb_failed: boolean;
  /** Music tracks heard in this cutscene. */
  music: MusicMatch[];
  /** Track keys whose length equals the video's: a guess for music the game plays separately. */
  music_possible: string[];
  music_analyzed: boolean;
}

export interface MusicMatch {
  track: string;
  score: number;
  /** seconds into the cutscene */
  at: number;
  until: number;
  /** seconds into the music track */
  track_at: number;
}

export interface UsedIn {
  rel: string;
  name: string;
  at: number;
  until: number;
  track_at: number;
  /** Linked by equal length only. */
  possible: boolean;
}

export interface MusicItem {
  key: string;
  pck: string;
  id: number;
  seconds: number;
  channels: number;
  label: string | null;
  /** Most specific Wwise state name the game uses for it (recovered from game data). */
  name: string | null;
  states: string[];
  events: string[];
  used_in: UsedIn[];
}

export interface MusicProgress {
  game: GameSlug;
  phase: 'index' | 'match' | 'done';
  done: number;
  total: number;
}

export interface MusicList {
  tracks: MusicItem[];
  analyzed: number;
  cutscenes: number;
  busy: MusicProgress | null;
}

export interface PlayInfo {
  path: string;
  codec: string;
  plan: string;
  channel: number | null;
  cached: boolean;
}

export interface SubtitleData {
  languages: string[];
  lang: string | null;
  cues: { start: number; end: number; text: string }[];
}

export interface Settings {
  game_roots: Record<string, string>;
  ffmpeg: string | null;
  vgmstream: string | null;
  extra_key_dirs: string[];
  audio_labels: Record<string, Record<string, string>>;
  preferred_audio: Record<string, number>;
  language: 'th' | 'en';
  export_dir: string | null;
  export_format: 'mp4' | 'mkv';
  export_skip_existing: boolean;
  export_bgm_track: boolean;
  export_music_files: boolean;
  export_subtitles: string[];
  export_srt: boolean;
  auto_music: boolean;
  music_labels: Record<string, string>;
  auto_watch: boolean;
  prefetch_thumbs: boolean;
  cache_limit_gb: number;
}

export interface ToolsInfo {
  ffmpeg: string;
  vgmstream: string;
  ffmpeg_ok: boolean;
  vgmstream_ok: boolean;
  data_dir: string;
  repo_root: string | null;
  key_dirs: string[];
}

export interface KeyInfo {
  counts: { bundled: number; keys_latest: number; external_aes: number; external_legacy: number; runtime: number; user: number };
  catalog_file: string | null;
  catalog_updated: number | null;
}

export interface ThumbEvent {
  game: GameSlug;
  rel: string;
  path: string | null;
  error: string | null;
}

export interface LibraryEvent {
  game: GameSlug;
  reason: string;
  new: number;
  changed: number;
  removed: number;
  version: string | null;
  version_changed: boolean;
}

export interface ExportProgress {
  job: string;
  done: number;
  total: number;
  current: string;
  ok: number;
  skipped: number;
  failed: string[];
  finished: boolean;
  out_dir: string;
}

export const api = {
  listGames: () => invoke<GameInfo[]>('list_games'),
  scan: (game?: GameSlug) => invoke<void>('scan', { game: game ?? null }),
  listItems: (game: GameSlug) => invoke<Item[]>('list_items', { game }),
  requestThumbs: (game: GameSlug, rels: string[]) => invoke<void>('request_thumbs', { game, rels }),
  preparePlay: (game: GameSlug, rel: string, channel: number | null) =>
    invoke<PlayInfo>('prepare_play', { game, rel, channel }),
  exportItems: (
    game: GameSlug,
    rels: string[],
    outDir: string,
    format: 'mp4' | 'mkv',
    skipExisting: boolean,
    includeBgm: boolean,
    musicFiles: boolean,
    subtitleLangs: string[],
    subtitleFiles: boolean,
  ) => invoke<string>('export_items', { game, rels, outDir, format, skipExisting, includeBgm, musicFiles, subtitleLangs, subtitleFiles }),
  getSubtitles: (game: GameSlug, rel: string | null, lang: string | null, channel: number | null = null) =>
    invoke<SubtitleData>('get_subtitles', { game, rel, lang, channel }),
  subtitleFont: (game: GameSlug, lang: string) => invoke<string | null>('subtitle_font', { game, lang }),
  prepareBgm: (game: GameSlug, rel: string) => invoke<string>('prepare_bgm', { game, rel }),
  cancelJob: (job: string) => invoke<void>('cancel_job', { job }),
  getSettings: () => invoke<Settings>('get_settings'),
  saveSettings: (settings: Settings) => invoke<void>('save_settings', { settings }),
  toolsInfo: () => invoke<ToolsInfo>('tools_info'),
  keyInfo: () => invoke<KeyInfo>('key_info'),
  importKeys: (game: GameSlug, path: string) => invoke<string>('import_keys', { game, path }),
  refreshKeys: () => invoke<KeyInfo>('refresh_keys'),
  reveal: (path: string) => invoke<void>('reveal', { path }),
  clearCache: (what: 'thumbs' | 'cache') => invoke<void>('clear_cache', { what }),
  listMusic: (game: GameSlug) => invoke<MusicList>('list_music', { game }),
  analyzeMusic: (game: GameSlug) => invoke<void>('analyze_music', { game }),
  prepareMusic: (game: GameSlug, key: string) => invoke<string>('prepare_music', { game, key }),
  setMusicLabel: (game: GameSlug, key: string, label: string) => invoke<void>('set_music_label', { game, key, label }),
  exportMusic: (game: GameSlug, keys: string[], outDir: string, format: 'wav' | 'flac', skipExisting: boolean) =>
    invoke<string>('export_music', { game, keys, outDir, format, skipExisting }),
  log: (msg: string) => invoke<void>('ui_log', { msg }).catch(() => {}),
};

/**
 * URL for a file in the app data folder, served by the Rust `media://`
 * protocol (Range-capable; only paths inside the data folder resolve).
 * WebView2 exposes custom schemes as http://<scheme>.localhost/.
 */
export const fileUrl = (p: string, bust?: number | string) =>
  `${convertFileSrc('', 'media')}${encodeURIComponent(p)}` + (bust !== undefined ? `?v=${bust}` : '');

export function on<T>(event: string, cb: (payload: T) => void): Promise<UnlistenFn> {
  return listen<T>(event, (e) => cb(e.payload));
}

export function formatBytes(bytes: number): string {
  if (!bytes) return '0 B';
  const k = 1024;
  const sizes = ['B', 'KB', 'MB', 'GB'];
  const i = Math.min(sizes.length - 1, Math.floor(Math.log(bytes) / Math.log(k)));
  return `${(bytes / Math.pow(k, i)).toFixed(i >= 2 ? 1 : 0)} ${sizes[i]}`;
}

export function compareVersions(a: string, b: string): number {
  const pa = a.split(/[.-]/).map((x) => parseInt(x, 10) || 0);
  const pb = b.split(/[.-]/).map((x) => parseInt(x, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const d = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (d) return d;
  }
  return 0;
}

export function formatTime(sec: number): string {
  const s = Math.max(0, Math.round(sec));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, '0')}`;
}

/** Display name of a music track: the user's label, else "BGM <id>". */
/** "State_Planarcadia_Combat_Gluttony_QTE_Intro" -> "Planarcadia Combat Gluttony QTE Intro" */
export const prettyWwise = (s: string) => s.replace(/^(State|Ev|EV|Play)_/, '').replace(/_/g, ' ');

export const trackTitle = (t: { label: string | null; name?: string | null; id: number }) =>
  t.label ?? (t.name ? prettyWwise(t.name) : `BGM ${t.id}`);

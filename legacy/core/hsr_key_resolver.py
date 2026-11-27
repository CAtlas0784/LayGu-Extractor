"""Centralized HSR USM key resolution.

One place decides which decryption material applies to a USM file and where it
came from. Sources, in priority order:

1. ``runtime_video_keys.jsonl`` — AES keys / input pairs captured from the
   running game (game-derived, highest trust).
2. ``assets/usm_aes_catalog.json`` — the curated per-file VideoAES catalog
   (video AES + optional HCA audio key) imported from the hoyo-files project.
   Every entry shipped with it passed the local H.264 start-code oracle against
   the exact local file (see ``tools/validate_external_keys.py``).
3. ``output/hsr-user-keys.json`` — keys the user imported through the UI.
4. ``keys_latest.json`` — community per-version legacy (Sofdec2) keys.
5. ``assets/usm_keys.json`` — the bundled legacy key set.

Provenance is recorded for every candidate; key values are never logged by
this module. Name matching is deliberately conservative: exact stem,
case-insensitive, plus the _f/_m gender-variant expansion the game itself
uses. There is intentionally NO fuzzy or version-adjacent matching —
``…_1510`` and ``…_1511`` are different files with different keys.
"""
import json
import struct
from dataclasses import dataclass, field
from pathlib import Path
from typing import Dict, List, Optional

VIDEOAES_NONCE_MARKER = b"<NULL>\x00VIDEO_HDRINFO\x00"

SOURCE_RUNTIME = "runtime_capture"
SOURCE_EXTERNAL = "external_catalog"
SOURCE_USER = "user_import"
SOURCE_KEYS_LATEST = "keys_latest"
SOURCE_BUNDLED = "bundled"

SOURCE_ORDER = {
    SOURCE_RUNTIME: 0,
    SOURCE_EXTERNAL: 1,
    SOURCE_USER: 2,
    SOURCE_KEYS_LATEST: 3,
    SOURCE_BUNDLED: 4,
}


@dataclass(frozen=True)
class KeyCandidate:
    kind: str                 # "aes" | "legacy" | "legacy_audio"
    value: object             # bytes for aes, int for legacy
    source: str               # one of the SOURCE_* constants
    source_detail: str = ""   # e.g. "keys_latest@1.5" — never contains a key value
    validated: Optional[bool] = None  # True after oracle/probe verification


@dataclass
class Resolution:
    usm_path: str
    encryption: str           # "videoaes" | "legacy" | "plain" | "unknown"
    nonce: Optional[bytes]
    candidates: List[KeyCandidate] = field(default_factory=list)

    @property
    def best(self) -> Optional[KeyCandidate]:
        for candidate in self.candidates:
            if candidate.validated is not False:
                return candidate
        return self.candidates[0] if self.candidates else None

    def has_kind(self, kind: str) -> bool:
        return any(c.kind == kind for c in self.candidates)

    def provenance(self) -> str:
        if not self.candidates:
            return "none"
        return "; ".join(f"{c.source}{'/' + c.source_detail if c.source_detail else ''}"
                         + (" [verified]" if c.validated else "")
                         for c in self.candidates)


def read_videoaes_nonce(usm_path: str) -> Optional[bytes]:
    """8-byte VideoAES nonce from the @SFV packets (None = very old USM).
    The nonce table may not sit in the first @SFV packet (Persistent copies
    differ), so packets are scanned until the marker is found."""
    try:
        with open(usm_path, "rb") as handle:
            while True:
                hdr = handle.read(8)
                if len(hdr) < 8:
                    return None
                magic = hdr[:4]
                size = struct.unpack(">I", hdr[4:8])[0]
                chunk = handle.read(size)
                if magic == b"@SFV":
                    payload = chunk[chunk[1]:]
                    at = payload.find(VIDEOAES_NONCE_MARKER)
                    if at >= 8:
                        return payload[at - 8:at]
    except OSError:
        return None


def encryption_of(usm_path: str) -> str:
    nonce = read_videoaes_nonce(usm_path)
    if nonce is None:
        return "unknown"
    return "videoaes" if any(nonce) else "legacy-or-plain"


class HsrKeyResolver:
    """Loads every legitimate key source and resolves per-file candidates."""

    def __init__(self, base_dir: Optional[str] = None):
        self.base_dir = Path(base_dir) if base_dir else Path(__file__).resolve().parents[2]
        self.legacy_bundled: Dict[str, int] = {}
        self.legacy_latest: Dict[str, List[tuple]] = {}  # stem -> [(version, key)]
        self.external_aes: Dict[str, dict] = {}          # stem -> {"aes":…, "audio":…}
        self.runtime_aes: Dict[str, bytes] = {}
        self.runtime_audio: Dict[str, int] = {}
        self.runtime_pairs: Dict[str, tuple] = {}        # variant-group -> (first, second)
        self.user_entries: Dict[str, dict] = {}          # stem -> entry
        self.user_import_path = self.base_dir / "output" / "hsr-user-keys.json"
        self.load_all()

    # ---------------- loading ----------------

    def load_all(self):
        self._load_bundled()
        self._load_latest()
        self._load_external()
        self._load_runtime()
        self._load_user()

    def _load_bundled(self):
        path = self.base_dir / "assets" / "usm_keys.json"
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
            self.legacy_bundled = {k: int(v) for k, v in data.items()
                                   if isinstance(v, (int, str)) and str(v).lstrip("-").isdigit()}
        except (OSError, ValueError):
            self.legacy_bundled = {}

    def _load_latest(self):
        path = self.base_dir / "assets" / "keys_latest.json"
        table: Dict[str, List[tuple]] = {}
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
            keymap = data.get("StarRail", {}).get("KeyMap", {})
            for version, entries in keymap.items():
                for stem, value in entries.items():
                    try:
                        table.setdefault(stem.lower(), []).append((str(version), int(value)))
                    except (ValueError, TypeError):
                        continue
        except (OSError, ValueError):
            pass
        for entries in table.values():
            entries.sort(key=lambda pair: _version_sort_key(pair[0]), reverse=True)
        self.legacy_latest = table

    def _load_external(self):
        path = self.base_dir / "assets" / "usm_aes_catalog.json"
        data = None
        try:
            data = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            data = None
        if isinstance(data, dict):
            provenance = data.get("_provenance", {})
            detail = f"hoyofiles@{str(provenance.get('source_commit', ''))[:8]}"
            self.external_provenance_detail = detail
            self.external_aes = {
                k.lower(): v for k, v in data.get("keys", {}).items()
                if isinstance(v, dict) and v.get("aes")
            }
        else:
            self.external_aes = {}
            self.external_provenance_detail = ""
        # The upstream catalog also carries per-file legacy mask keys (16-hex
        # strings) for newer files the bundled/latest sets predate. Zero keys
        # mean "plain file", which the resolver represents by NOT listing one.
        self.external_mask: Dict[str, int] = {}
        raw = data.get("keys", {}) if isinstance(data, dict) else {}
        for name, entry in raw.items():
            if isinstance(entry, str) and len(entry) == 16 and entry.lower() != "0" * 16:
                try:
                    self.external_mask[name.lower()] = int(entry, 16)
                except ValueError:
                    continue

    def _load_runtime(self):
        path = self.base_dir / "output" / "videos" / "runtime_video_keys.jsonl"
        try:
            lines = path.read_text(encoding="utf-8").splitlines()
        except OSError:
            return
        for line in lines:
            try:
                row = json.loads(line)
            except ValueError:
                continue
            if row.get("type") not in {"video_aes_key", "video_aes_audio_key"} or not row.get("path"):
                continue
            stem = Path(row["path"]).stem.lower()
            if row.get("key_hex"):
                try:
                    key = bytes.fromhex(row["key_hex"])
                    if len(key) == 16:
                        self.runtime_aes[stem] = key
                        first, second = row.get("first"), row.get("second")
                        if first is not None and second is not None:
                            group = stem[:-2] if stem.endswith(("_f", "_m")) else stem
                            self.runtime_pairs.setdefault(group, (int(first), int(second)))
                except ValueError:
                    pass
            if row.get("audio_key_hex"):
                try:
                    self.runtime_audio[stem] = int(row["audio_key_hex"], 16)
                except ValueError:
                    pass

    def _load_user(self):
        try:
            data = json.loads(self.user_import_path.read_text(encoding="utf-8"))
            entries = data.get("entries", {}) if isinstance(data, dict) else {}
            self.user_entries = {k.lower(): v for k, v in entries.items()
                                 if isinstance(v, dict)}
        except (OSError, ValueError):
            self.user_entries = {}

    def reload(self):
        self.load_all()

    # ---------------- name matching ----------------

    @staticmethod
    def _lookup(table: Dict[str, object], stem: str):
        """Exact + case-insensitive stem lookup. No fuzzy matching: near names
        are different files with different keys."""
        if stem in table:
            return table[stem]
        return table.get(stem.lower())

    # ---------------- resolution ----------------

    def resolve(self, usm_path: str) -> Resolution:
        path = Path(usm_path)
        stem = path.stem
        encryption = encryption_of(usm_path)
        nonce = read_videoaes_nonce(usm_path)
        resolution = Resolution(usm_path=usm_path, encryption=encryption, nonce=nonce)
        candidates: List[KeyCandidate] = []

        # runtime AES (game-derived) — includes gender-variant pair derivation
        runtime = self._lookup(self.runtime_aes, stem)
        if runtime is not None:
            candidates.append(KeyCandidate("aes", runtime, SOURCE_RUNTIME,
                                           "captured from the running game", True))
        else:
            group = stem[:-2].lower() if stem.lower().endswith(("_f", "_m")) else stem.lower()
            pair = self.runtime_pairs.get(group)
            if pair is not None:
                derived = self._derive_variant_key(pair, stem)
                if derived is not None:
                    candidates.append(KeyCandidate("aes", derived, SOURCE_RUNTIME,
                                                   "derived from captured input pair", True))

        # curated external catalog (oracle-validated per local file)
        external = self._lookup(self.external_aes, stem)
        if external is not None:
            candidates.append(KeyCandidate("aes", bytes.fromhex(external["aes"]),
                                           SOURCE_EXTERNAL,
                                           getattr(self, "external_provenance_detail", ""),
                                           True))

        # user-imported entries
        user = self._lookup(self.user_entries, stem)
        if user is not None:
            kind = user.get("kind", "legacy")
            try:
                if kind == "aes":
                    candidates.append(KeyCandidate("aes", bytes.fromhex(user["value"]),
                                                   SOURCE_USER, user.get("detail", ""),
                                                   user.get("validated")))
                else:
                    candidates.append(KeyCandidate("legacy", int(user["value"]),
                                                   SOURCE_USER, user.get("detail", ""),
                                                   user.get("validated")))
            except (ValueError, TypeError, KeyError):
                pass

        # legacy sets — only meaningful for non-AES files, still listed so the
        # UI can show why a legacy key was tried and rejected on an AES file
        mask = self._lookup(getattr(self, "external_mask", {}), stem)
        if mask is not None:
            candidates.append(KeyCandidate("legacy", mask, SOURCE_EXTERNAL,
                                           getattr(self, "external_provenance_detail", ""),
                                           None))
        latest = self._lookup(self.legacy_latest, stem)
        if latest:
            version, value = latest[0]
            extra = f"@{version}" + (f" (+{len(latest) - 1} older)" if len(latest) > 1 else "")
            candidates.append(KeyCandidate("legacy", value, SOURCE_KEYS_LATEST,
                                           extra, None))
        bundled = self._lookup(self.legacy_bundled, stem)
        if bundled is not None:
            candidates.append(KeyCandidate("legacy", bundled, SOURCE_BUNDLED, "", None))

        # order by source priority, keep insertion order within a source
        candidates.sort(key=lambda c: SOURCE_ORDER.get(c.source, 99))
        # deduplicate identical (kind, value) pairs keeping the highest priority
        seen = set()
        unique = []
        for candidate in candidates:
            token = (candidate.kind, candidate.value if candidate.kind == "legacy"
                     else candidate.value.hex())
            if token in seen:
                continue
            seen.add(token)
            unique.append(candidate)
        resolution.candidates = unique
        return resolution

    def _derive_variant_key(self, pair: tuple, stem: str) -> Optional[bytes]:
        from hashlib import pbkdf2_hmac
        first, second = pair
        password = (f"VideoAES_Seed_7svc05j3vc|{first // 10**16:02d}|"
                    f"{first % 10**16:016d}|{second:020d}").encode("utf-8")
        salt = f"VideoAES_Salt_yzt89k1huq|{stem}".encode("utf-8")
        return pbkdf2_hmac("sha1", password, salt, 10_000, 16)

    # ---------------- audio keys ----------------

    def audio_key_for(self, usm_path: str) -> Optional[int]:
        """HCA audio key for a USM: runtime capture, then external catalog
        (its per-file audio entry), then the file's legacy key."""
        stem = Path(usm_path).stem
        runtime = self._lookup(self.runtime_audio, stem)
        if runtime is not None:
            return runtime
        external = self._lookup(self.external_aes, stem)
        if external and external.get("audio"):
            try:
                return int(external["audio"], 16)
            except ValueError:
                pass
        user = self._lookup(self.user_entries, stem)
        if user and user.get("kind") == "legacy_audio":
            try:
                return int(user["value"], 16)
            except ValueError:
                pass
        legacy = self._lookup(self.legacy_latest, stem) or \
            ([(None, self._lookup(self.legacy_bundled, stem))]
             if self._lookup(self.legacy_bundled, stem) is not None else None)
        if legacy:
            return legacy[0][1]
        return None

    # ---------------- user import ----------------

    def import_user_keys(self, import_path: str) -> dict:
        """Accept several community key-file shapes. Returns a summary dict.
        Accepted entry values: int/decimal-string legacy keys, 32-hex AES keys,
        and {'aes': hex, 'audio': hex} objects (hoyo-files shape)."""
        raw = Path(import_path).read_text(encoding="utf-8")
        data = json.loads(raw)
        # normalize container shapes into {stem: entry}
        entries: Dict[str, dict] = {}
        if isinstance(data, dict) and "StarRail" in data and "KeyMap" in data.get("StarRail", {}):
            for version, table in data["StarRail"]["KeyMap"].items():
                for stem, value in table.items():
                    entries[f"{stem}@{version}"] = {"kind": "legacy", "value": str(value),
                                                    "detail": f"imported@{version}"}
        elif isinstance(data, dict) and "keys" in data and "_provenance" in data:
            for stem, value in data["keys"].items():
                if isinstance(value, dict) and value.get("aes"):
                    entries[stem] = {"kind": "aes", "value": value["aes"],
                                     "audio": value.get("audio", ""),
                                     "detail": "catalog import"}
        elif isinstance(data, dict):
            for name, value in data.items():
                stem = Path(str(name).replace("\\", "/")).stem
                if isinstance(value, dict) and value.get("aes"):
                    entries[stem] = {"kind": "aes", "value": value["aes"],
                                     "audio": value.get("audio", ""),
                                     "detail": "user import"}
                elif isinstance(value, str) and len(value) == 32:
                    entries[stem] = {"kind": "aes", "value": value, "detail": "user import"}
                elif isinstance(value, str) and value.isdigit():
                    entries[stem] = {"kind": "legacy", "value": value, "detail": "user import"}
                elif isinstance(value, int):
                    entries[stem] = {"kind": "legacy", "value": str(value), "detail": "user import"}
                elif isinstance(value, str) and ":" in value:
                    dec, _, aes = value.partition(":")
                    entries[stem] = {"kind": "aes", "value": aes.strip(), "audio": "",
                                     "detail": f"legacy {dec.strip()}"}
        # merge into the persisted user file
        stored = {}
        try:
            stored = json.loads(self.user_import_path.read_text(encoding="utf-8")).get("entries", {})
        except (OSError, ValueError):
            stored = {}
        accepted = 0
        for stem, entry in entries.items():
            value = entry.get("value", "")
            ok = (entry.get("kind") == "aes" and len(value) == 32
                  and all(c in "0123456789abcdefABCDEF" for c in value)) \
                or (entry.get("kind") == "legacy" and str(value).lstrip("-").isdigit())
            if not ok:
                continue
            entry["added_utc"] = time_utc()
            entry["source_file"] = str(import_path)
            stored[stem.lower()] = entry
            accepted += 1
        self.user_import_path.parent.mkdir(parents=True, exist_ok=True)
        self.user_import_path.write_text(
            json.dumps({"entries": stored}, indent=1, sort_keys=True), encoding="utf-8")
        self._load_user()
        return {"accepted": accepted, "offered": len(entries),
                "total_stored": len(stored)}


def time_utc() -> str:
    from datetime import datetime, timezone
    return datetime.now(timezone.utc).strftime("%Y-%m-%d %H:%M:%S UTC")


def _version_sort_key(version: str):
    parts = []
    for token in version.replace("-", ".").split("."):
        parts.append(int(token) if token.isdigit() else 0)
    return parts


def external_catalog_validation(root: Optional[Path] = None) -> Optional[dict]:
    """The recorded oracle validation of the bundled external catalog, if run."""
    root = root or Path(__file__).resolve().parents[2]
    path = root / "output" / "external-catalogs" / "validation-results.json"
    try:
        return json.loads(path.read_text(encoding="utf-8")).get("stats")
    except (OSError, ValueError):
        return None

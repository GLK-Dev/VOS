"""On-disk cache of processed frames keyed by content hash, with LRU eviction."""

import hashlib
import os
from collections import OrderedDict


def content_key(data: bytes, params: str) -> str:
    """Hash the source bytes together with the pipeline parameters."""
    return hashlib.sha256(data + params.encode()).hexdigest()


class FrameCache:
    def __init__(self, root: str, max_entries: int = 256):
        self.root = root
        self.max_entries = max_entries
        self._lru = OrderedDict()

    def get(self, key: str):
        """Return cached bytes and mark the entry as recently used."""
        if key not in self._lru:
            return None
        self._lru.move_to_end(key)
        with open(os.path.join(self.root, key), "rb") as handle:
            return handle.read()

    def put(self, key: str, data: bytes) -> None:
        """Store bytes and evict the least recently used entry when full."""
        with open(os.path.join(self.root, key), "wb") as handle:
            handle.write(data)
        self._lru[key] = True
        self._lru.move_to_end(key)
        while len(self._lru) > self.max_entries:
            old, _ = self._lru.popitem(last=False)
            os.remove(os.path.join(self.root, old))

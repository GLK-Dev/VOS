from pixelflow.cache import FrameCache


def test_evicts_least_recently_used(tmp_path):
    cache = FrameCache(str(tmp_path), max_entries=1)
    cache.put("a", b"1")
    cache.put("b", b"2")
    assert cache.get("a") is None
    assert cache.get("b") == b"2"

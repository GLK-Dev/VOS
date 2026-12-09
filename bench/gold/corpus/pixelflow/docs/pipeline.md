# Pipeline stages

1. **decode** reads PNG and JPEG headers and returns raw RGBA frames.
2. **resize** scales frames with bilinear or Lanczos resampling.
3. **color** converts between sRGB and linear RGB and applies gamma.
4. **cache** stores processed frames on disk keyed by a content hash, with LRU eviction.

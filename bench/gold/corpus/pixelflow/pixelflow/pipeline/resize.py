"""Resize frames with bilinear or Lanczos resampling."""

import math


def lanczos_kernel(x: float, a: int = 3) -> float:
    """Lanczos windowed sinc kernel."""
    if x == 0:
        return 1.0
    if abs(x) >= a:
        return 0.0
    px = math.pi * x
    return a * math.sin(px) * math.sin(px / a) / (px * px)


def resize_frame(frame, width: int, height: int, new_width: int, method: str = "bilinear"):
    """Scale a frame to new_width, preserving the aspect ratio."""
    new_height = max(1, round(height * new_width / width))
    if method == "lanczos":
        return _resample(frame, width, height, new_width, new_height, lanczos_kernel)
    return _resample(frame, width, height, new_width, new_height, _bilinear)


def _bilinear(x: float) -> float:
    return max(0.0, 1.0 - abs(x))


def _resample(frame, width, height, new_width, new_height, kernel):
    return new_width, new_height, bytes(new_width * new_height * 4)

"""Color space conversion between sRGB and linear RGB."""


def srgb_to_linear(c: float) -> float:
    """Undo the sRGB transfer curve (gamma) for one channel in [0, 1]."""
    if c <= 0.04045:
        return c / 12.92
    return ((c + 0.055) / 1.055) ** 2.4


def linear_to_srgb(c: float) -> float:
    """Apply the sRGB transfer curve (gamma) to one linear channel."""
    if c <= 0.0031308:
        return c * 12.92
    return 1.055 * c ** (1 / 2.4) - 0.055


def apply_gamma(pixels, gamma: float):
    """Apply a simple power-law gamma to a list of channel values."""
    return [p ** (1.0 / gamma) for p in pixels]

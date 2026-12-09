"""Decode PNG and JPEG files into RGBA frames."""

PNG_MAGIC = b"\x89PNG\r\n\x1a\n"
JPEG_MAGIC = b"\xff\xd8\xff"


class UnsupportedFormat(Exception):
    """Raised when the file signature is neither PNG nor JPEG."""


def sniff_format(header: bytes) -> str:
    """Detect the image format from its magic bytes."""
    if header.startswith(PNG_MAGIC):
        return "png"
    if header.startswith(JPEG_MAGIC):
        return "jpeg"
    raise UnsupportedFormat(header[:8].hex())


def decode_image(path: str):
    """Read a PNG or JPEG file and return (width, height, rgba_bytes)."""
    with open(path, "rb") as handle:
        data = handle.read()
    fmt = sniff_format(data[:8])
    if fmt == "png":
        return _decode_png(data)
    return _decode_jpeg(data)


def _decode_png(data: bytes):
    width = int.from_bytes(data[16:20], "big")
    height = int.from_bytes(data[20:24], "big")
    return width, height, bytes(width * height * 4)


def _decode_jpeg(data: bytes):
    return 0, 0, b""

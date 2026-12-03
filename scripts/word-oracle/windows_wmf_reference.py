"""Project an archived Word WMF onto another Windows display reference."""

import ctypes
from ctypes import wintypes
from functools import lru_cache
from math import floor
import struct
import sys

from check_platform_coordinates import require

WMF_PHYSICAL_UNITS = 128
WMF_MIN_PHYSICAL_WINDOW = 21
EMF_SIGNATURE = b' EMF'


@lru_cache(maxsize=1)
def screen_reference():
    if sys.platform != 'win32':
        return None
    user = ctypes.WinDLL('user32', use_last_error=True)
    gdi = ctypes.WinDLL('gdi32', use_last_error=True)
    user.GetDC.argtypes = (wintypes.HWND,)
    user.GetDC.restype = wintypes.HDC
    user.ReleaseDC.argtypes = (wintypes.HWND, wintypes.HDC)
    user.ReleaseDC.restype = ctypes.c_int
    gdi.GetDeviceCaps.argtypes = (wintypes.HDC, ctypes.c_int)
    gdi.GetDeviceCaps.restype = ctypes.c_int
    dc = user.GetDC(None)
    require(bool(dc), 'Windows display reference unavailable')
    try:
        # HORZRES, VERTRES, HORZSIZE, VERTSIZE.
        values = tuple(gdi.GetDeviceCaps(dc, code) for code in (8, 10, 4, 6))
    finally:
        user.ReleaseDC(None, dc)
    require(all(value > 0 for value in values), 'Invalid Windows display reference')
    return values


def physical_wmf_pdf_projection(wmf, page_emf, runtime):
    """Return the Word PDF origin and device-dependent scale for the fixture."""
    if runtime is None:
        return None
    width, height = wmf_window(wmf)
    if min(width, height) < WMF_MIN_PHYSICAL_WINDOW:
        # Word uses the logical window in this branch.
        return None

    display, translation = word_picture_reference(page_emf)
    if display == runtime:
        return None
    paper = emf_reference(page_emf)
    origin = tuple(coordinate * 72 / nearest_pixel(density * 2540)
                   for coordinate, density in zip(translation, densities(paper)))
    physical = tuple(nearest_pixel(2540 * extent / WMF_PHYSICAL_UNITS)
                     for extent in (width, height))
    scale = []
    for old, new, extent in zip(densities(display), densities(runtime), physical):
        old_pixels, new_pixels = old * extent, new * extent
        # GDI rounds the physical frame to a device-pixel viewport before
        # mapping the WMF logical window. Compare at the runtime viewport's
        # scale while keeping the Word placement and comparison tolerance.
        require(nearest_pixel(old_pixels) and nearest_pixel(new_pixels),
                'WMF reference frame too small for physical projection')
        scale.append((nearest_pixel(new_pixels) / new_pixels)
                     / (nearest_pixel(old_pixels) / old_pixels))
    return origin, tuple(scale)


def nearest_pixel(value):
    return floor(value + .5)


def densities(reference):
    width, height, mm_width, mm_height = reference
    return width / (100 * mm_width), height / (100 * mm_height)


def wmf_window(wmf):
    require(len(wmf) >= 18 and wmf[:4] in (b'\x01\0\x09\0', b'\x02\0\x09\0'),
            'Expected a headerless WMF')
    offset = 18
    while offset + 6 <= len(wmf):
        words, function = struct.unpack_from('<IH', wmf, offset)
        size = 2 * words
        require(words >= 3 and offset + size <= len(wmf), 'Invalid WMF record length')
        if function == 0x020c:  # META_SETWINDOWEXT
            require(size == 10, 'Invalid WMF window record')
            height, width = struct.unpack_from('<hh', wmf, offset + 6)
            require(width > 0 and height > 0, 'Invalid WMF window extent')
            return width, height
        offset += size
    raise ValueError('WMF window extent missing')


def emf_reference(emf):
    require(len(emf) >= 88 and emf[:4] == b'\x01\0\0\0' and emf[40:44] == EMF_SIGNATURE,
            'Invalid Word EMF header')
    values = struct.unpack_from('<4i', emf, 72)
    require(all(value > 0 for value in values), 'Invalid Word EMF reference device')
    return values


def word_picture_reference(emf):
    offset = 0
    picture_reference = None
    while offset + 8 <= len(emf):
        kind, size = struct.unpack_from('<II', emf, offset)
        require(size >= 8 and offset + size <= len(emf), 'Invalid Word EMF record length')
        if kind == 70 and emf[offset + 12:offset + 16] == b'EMF+':  # EMR_GDICOMMENT
            end = offset + size
            signature = emf.find(EMF_SIGNATURE, offset + 52, end)
            header = signature - 40
            if signature != -1 and emf[header:header + 4] == b'\x01\0\0\0':
                picture_reference = emf_reference(emf[header:end])
        elif kind == 35 and picture_reference is not None:  # EMR_SETWORLDTRANSFORM
            require(size == 32, 'Invalid Word picture placement record')
            sx, skew_y, skew_x, sy, x, y = struct.unpack_from('<6f', emf, offset + 8)
            require(skew_x == skew_y == 0 and sx > 0 and sy > 0,
                    'Expected unrotated Word picture placement')
            return picture_reference, (x, y)
        offset += size
    raise ValueError('Word picture reference and placement missing')

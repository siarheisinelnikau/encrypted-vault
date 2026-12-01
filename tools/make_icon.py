"""Render the original vault-door icon without imaging dependencies."""
from pathlib import Path
import binascii
import struct
import zlib

ROOT = Path(__file__).resolve().parents[1]

def rounded(x, y, left, top, right, bottom, radius):
    dx = max(left + radius - x, 0, x - (right - radius))
    dy = max(top + radius - y, 0, y - (bottom - radius))
    return left <= x <= right and top <= y <= bottom and dx * dx + dy * dy <= radius * radius

def pixel(x, y):
    if not rounded(x, y, .03, .03, .97, .97, .21):
        return (0, 0, 0, 0)
    case = (31, 86, 78, 255)
    door = (230, 242, 238, 255)
    if not rounded(x, y, .19, .23, .81, .77, .12):
        return case
    if not rounded(x, y, .27, .31, .73, .69, .045):
        return door
    distance = (x - .46) ** 2 + (y - .50) ** 2
    if distance >= .057 ** 2 and (distance <= .139 ** 2 or .46 <= x <= .68 and .46 <= y <= .54):
        return door
    return case

def chunk(kind, data):
    return struct.pack('>I', len(data)) + kind + data + struct.pack('>I', binascii.crc32(kind + data) & 0xffffffff)

def png(size):
    rows = bytearray()
    for y in range(size):
        rows.append(0)
        for x in range(size):
            samples = [pixel((x+(sx+.5)/4)/size, (y+(sy+.5)/4)/size) for sy in range(4) for sx in range(4)]
            alpha = sum(p[3] for p in samples)
            rgb = [round(sum(p[c]*p[3] for p in samples)/alpha) if alpha else 0 for c in range(3)]
            rows.extend(rgb + [round(alpha/16)])
    return b'\x89PNG\r\n\x1a\n' + chunk(b'IHDR', struct.pack('>IIBBBBB', size,size,8,6,0,0,0)) + chunk(b'IDAT', zlib.compress(bytes(rows),9)) + chunk(b'IEND', b'')

if __name__ == '__main__':
    sizes = [16, 20, 24, 32, 40, 48, 64, 80, 96, 128, 256]
    images = [png(size) for size in sizes]
    offset = 6 + 16 * len(sizes)
    ico = bytearray(struct.pack('<HHH', 0, 1, len(sizes)))
    for size, data in zip(sizes, images):
        ico.extend(struct.pack('<BBBBHHII', size%256, size%256, 0, 0, 1, 32, len(data), offset))
        offset += len(data)
    ico.extend(b''.join(images))
    (ROOT / 'assets').mkdir(exist_ok=True)
    (ROOT / 'assets/app.ico').write_bytes(ico)
    (ROOT / 'assets/app.png').write_bytes(images[-1])

"""Standardize a bounded, local UnityFS v8 bundle without changing node bytes.

Format references reviewed before implementation:
* Local DoctorateTs/reference/Stronghold-Protocol-Remake/tools/decompress_ab.py
  SHA256 2b2be35e0807742f898dd84d4b38737a24697c187485ceba2a154b332599fc89.
  Its cited upstream is MooncellWiki/UnityPy commit 781badde6d636 (Kengxxiao).
  AK codecs 4/5 swap the LZ4 token nibbles and store match offsets big-endian.
* Installed UnityPy 1.25.4 BundleFile.read_fs/save_fs: NUL-terminated UTF-8
  strings, big-endian header/info, v8 header alignment 16; 0x80 means info at
  EOF, 0x200 pads the data start. Node offsets address the decoded stream.

No external repository code executes here. Only compression/container metadata
changes: versions, directory order, node names/flags/offsets and the entire raw
stream (including unreferenced gaps) remain intact. No SerializedFile is saved.

Limits reflect the readonly 2026-11-15 inventory of the 136 GameData/config
bundles: largest input 16,246,389 B, decoded 39,947,440 B, 305 blocks, 131,072 B
per block, 3,131 B block info, one node. Aggregate decoded data was 257,086,372 B;
this API handles one bundle at a time. Caps leave measured headroom and bound
allocation/token scanning. Larger or unfamiliar formats fail closed.
Measured on this host: standardizing the largest 39,947,440 B decoded bundle
took 1.96 s; the slowest of all 136 took 2.51 s (28.13 s including independent
reference/UnityPy cross-checks). This belongs in offline staging, not a UI tick.
"""
from __future__ import annotations

from dataclasses import dataclass
import hashlib
import struct
from typing import Any


MAX_INPUT_BYTES = 64 * 1024 * 1024
MAX_DECODED_BYTES = 128 * 1024 * 1024
MAX_BLOCK_BYTES = 1024 * 1024
MAX_INFO_BYTES = 1024 * 1024
MAX_BLOCKS = 2048
MAX_NODES = 4096
MAX_STRING_BYTES = 4096
MAX_NODE_HASH_BYTES = 2 * MAX_DECODED_BYTES
REFERENCE_SHA256 = "2b2be35e0807742f898dd84d4b38737a24697c187485ceba2a154b332599fc89"
REFERENCE_COMMIT = "781badde6d636"
_CODECS = (0, 2, 3, 4, 5)


class BundleCodecError(ValueError):
    """Unsupported or malformed local bundle; no partial output is returned."""


def _ensure(condition: bool, message: str) -> None:
    if not condition:
        raise BundleCodecError(message)


def _sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def _align16(position: int) -> int:
    return (position + 15) & ~15


class _Reader:
    def __init__(self, data: bytes):
        self.data, self.position = data, 0

    def take(self, size: int) -> bytes:
        _ensure(0 <= size <= len(self.data) - self.position, "Truncated UnityFS field")
        begin = self.position
        self.position += size
        return self.data[begin:self.position]

    def unpack(self, fmt: str):
        return struct.unpack(fmt, self.take(struct.calcsize(fmt)))

    def cstring(self) -> str:
        end = self.data.find(b"\0", self.position,
                             min(len(self.data), self.position + MAX_STRING_BYTES + 1))
        _ensure(end >= self.position, "Missing or oversized UnityFS string")
        value = self.take(end - self.position)
        self.take(1)
        try:
            return value.decode("utf8")
        except UnicodeDecodeError as error:
            raise BundleCodecError("Invalid UTF-8 UnityFS string") from error


def _lz4():
    # Optional only for explicitly requested local bundle standardization.
    try:
        import lz4.block
    except ImportError as error:
        raise BundleCodecError("Bundle standardization requires the worker's lz4 dependency") from error
    return lz4.block


def _ak_to_lz4(data: bytes, expected_size: int) -> bytes:
    """Bound and translate sequence headers; native LZ4 expands the matches."""
    _ensure(0 < expected_size <= MAX_DECODED_BYTES, "Invalid AK decoded block size")
    transformed = bytearray(data)
    position, produced = 0, 0

    def extended(length: int) -> int:
        nonlocal position
        if length == 15:
            while True:
                _ensure(position < len(data), "Truncated AK extended length")
                extra = data[position]
                position += 1
                length += extra
                _ensure(length <= expected_size - produced, "AK length exceeds decoded block")
                if extra != 255:
                    break
        return length

    while position < len(data):
        token = data[position]
        transformed[position] = ((token & 15) << 4) | (token >> 4)
        position += 1
        literal_length = extended(token & 15)
        _ensure(literal_length <= len(data) - position, "Truncated AK literal")
        _ensure(literal_length <= expected_size - produced, "AK literal exceeds decoded block")
        position += literal_length
        produced += literal_length
        if position == len(data):
            _ensure(produced == expected_size, "AK decoded length mismatch")
            return bytes(transformed)
        _ensure(produced < expected_size, "Trailing bytes after final AK literal")
        _ensure(position + 2 <= len(data), "Truncated AK match offset")
        offset = (data[position] << 8) | data[position + 1]
        _ensure(0 < offset <= produced, "Invalid AK match offset")
        transformed[position], transformed[position + 1] = data[position + 1], data[position]
        position += 2
        match_length = extended(token >> 4) + 4
        _ensure(match_length <= expected_size - produced, "AK match exceeds decoded block")
        produced += match_length
    raise BundleCodecError("Missing final AK literal sequence")


def _decode(data: bytes, size: int, codec: int) -> bytes:
    _ensure(codec in _CODECS, f"Unsupported UnityFS compression codec {codec}")
    if codec == 0:
        output = data
    else:
        if codec in (4, 5):
            data = _ak_to_lz4(data, size)
        try:
            output = _lz4().decompress(data, uncompressed_size=size)
        except BundleCodecError:
            raise
        except Exception as error:
            raise BundleCodecError("Invalid UnityFS LZ4 block") from error
    _ensure(len(output) == size, "UnityFS decoded block size mismatch")
    return output


@dataclass(frozen=True)
class _Bundle:
    version: int
    player_version: str
    engine_version: str
    flags: int
    info_compressed: int
    info_size: int
    payload_offset: int
    data_hash: bytes
    blocks: tuple[tuple[int, int, int], ...]
    nodes: tuple[dict[str, Any], ...]
    raw: bytes


def _parse(data: bytes) -> _Bundle:
    _ensure(isinstance(data, bytes), "UnityFS input must be immutable bytes")
    _ensure(32 <= len(data) <= MAX_INPUT_BYTES, "UnityFS input size exceeds supported bounds")
    reader = _Reader(data)
    _ensure(reader.cstring() == "UnityFS", "Not a UnityFS bundle")
    version, = reader.unpack(">I")
    _ensure(version == 8, f"Unsupported UnityFS format version {version}; expected 8")
    player, engine = reader.cstring(), reader.cstring()
    _ensure(bool(player) and bool(engine), "Missing UnityFS version string")
    file_size, info_compressed, info_size, flags = reader.unpack(">QIII")
    _ensure(file_size == len(data), "UnityFS advertised file size mismatch")
    _ensure(flags & 0x40 != 0, "UnityFS separate directory info is unsupported")
    _ensure(flags & ~0x2ff == 0, "Unknown or encrypted UnityFS archive flags")
    _ensure(flags & 63 in _CODECS, f"Unsupported UnityFS compression codec {flags & 63}")
    _ensure(24 <= info_size <= MAX_INFO_BYTES and 0 < info_compressed <= MAX_INFO_BYTES,
            "UnityFS block-info size exceeds supported bounds")
    header_end = _align16(reader.position)
    _ensure(header_end <= len(data), "Truncated UnityFS header alignment")
    _ensure(data[reader.position:header_end] == bytes(header_end - reader.position),
            "Nonzero UnityFS header alignment")
    info_offset = len(data) - info_compressed if flags & 0x80 else header_end
    _ensure(header_end <= info_offset <= len(data) - info_compressed,
            "UnityFS block-info extent is outside the file")
    info = _decode(data[info_offset:info_offset + info_compressed], info_size, flags & 63)
    info_reader = _Reader(info)
    data_hash = info_reader.take(16)
    block_count, = info_reader.unpack(">I")
    _ensure(0 < block_count <= MAX_BLOCKS, "UnityFS block count exceeds supported bounds")
    _ensure(block_count <= (len(info) - info_reader.position - 4) // 10,
            "Truncated UnityFS block table")
    blocks = []
    total_decoded, total_compressed = 0, 0
    for _ in range(block_count):
        uncompressed, compressed, block_flags = info_reader.unpack(">IIH")
        _ensure(0 < uncompressed <= MAX_BLOCK_BYTES and 0 < compressed <= MAX_INPUT_BYTES,
                "UnityFS block size exceeds supported bounds")
        _ensure(block_flags & ~0x7f == 0, "Unknown or encrypted UnityFS block flags")
        _ensure(block_flags & 63 in _CODECS,
                f"Unsupported UnityFS compression codec {block_flags & 63}")
        if block_flags & 63 == 0:
            _ensure(uncompressed == compressed, "Uncompressed UnityFS block size mismatch")
        total_decoded += uncompressed
        total_compressed += compressed
        _ensure(total_decoded <= MAX_DECODED_BYTES, "UnityFS decoded stream exceeds supported limit")
        _ensure(total_compressed <= len(data), "UnityFS compressed blocks exceed file size")
        blocks.append((uncompressed, compressed, block_flags))
    node_count, = info_reader.unpack(">I")
    _ensure(0 < node_count <= MAX_NODES, "UnityFS node count exceeds supported bounds")
    _ensure(node_count <= (len(info) - info_reader.position) // 21, "Truncated UnityFS node table")
    nodes, names, total_hashed = [], set(), 0
    for _ in range(node_count):
        offset, size, node_flags = info_reader.unpack(">QQI")
        name = info_reader.cstring()
        _ensure(bool(name) and name not in names, "Empty or duplicate UnityFS node name")
        names.add(name)
        _ensure(offset <= total_decoded and size <= total_decoded - offset,
                "UnityFS node lies outside the decoded stream")
        total_hashed += size
        _ensure(total_hashed <= MAX_NODE_HASH_BYTES, "UnityFS node hashing exceeds supported limit")
        nodes.append({"name": name, "offset": offset, "size": size, "flags": node_flags})
    _ensure(info_reader.position == len(info), "Unparsed bytes in UnityFS block info")
    unaligned_payload = header_end if flags & 0x80 else info_offset + info_compressed
    payload_offset = _align16(unaligned_payload) if flags & 0x200 else unaligned_payload
    payload_end = info_offset if flags & 0x80 else len(data)
    _ensure(payload_offset <= payload_end and total_compressed == payload_end - payload_offset,
            "UnityFS compressed payload lengths do not close")
    _ensure(data[unaligned_payload:payload_offset] == bytes(payload_offset - unaligned_payload),
            "Nonzero UnityFS payload alignment")
    # All counts, decoded sizes and payload extents are checked before expansion.
    position, raw = payload_offset, bytearray()
    for uncompressed, compressed, block_flags in blocks:
        raw.extend(_decode(data[position:position + compressed], uncompressed, block_flags & 63))
        position += compressed
    _ensure(len(raw) == total_decoded, "UnityFS decoded stream size mismatch")
    for node in nodes:
        view = memoryview(raw)[node["offset"]:node["offset"] + node["size"]]
        node["sha256"] = hashlib.sha256(view).hexdigest()
        view.release()
    return _Bundle(version, player, engine, flags, info_compressed, info_size, payload_offset,
                   data_hash, tuple(blocks), tuple(nodes), bytes(raw))


def _encode(raw: bytes, codec: int) -> tuple[bytes, int]:
    if codec == 0:
        return raw, 0
    try:
        compressed = _lz4().compress(raw, mode="default", store_size=False)
    except BundleCodecError:
        raise
    except Exception as error:
        raise BundleCodecError("UnityFS LZ4 encoding failed") from error
    return (compressed, 2) if len(compressed) < len(raw) else (raw, 0)


def _pack(bundle: _Bundle, codec: int) -> bytes:
    info = bytearray(bundle.data_hash + struct.pack(">I", len(bundle.blocks)))
    payload, offset = bytearray(), 0
    for size, _, old_flags in bundle.blocks:
        encoded, new_codec = _encode(bundle.raw[offset:offset + size], codec)
        info += struct.pack(">IIH", size, len(encoded), (old_flags & ~63) | new_codec)
        payload.extend(encoded)
        offset += size
    info += struct.pack(">I", len(bundle.nodes))
    for node in bundle.nodes:
        info += struct.pack(">QQI", node["offset"], node["size"], node["flags"])
        info += node["name"].encode("utf8") + b"\0"
    encoded_info, info_codec = _encode(bytes(info), codec)
    # Write combined info at the front and pad the payload start to 16 bytes.
    header = bytearray(b"UnityFS\0" + struct.pack(">I", bundle.version))
    header += bundle.player_version.encode("utf8") + b"\0"
    header += bundle.engine_version.encode("utf8") + b"\0"
    size_offset = len(header)
    header += struct.pack(">QIII", 0, len(encoded_info), len(info), 0x240 | info_codec)
    header += bytes(_align16(len(header)) - len(header))
    output = header + encoded_info
    output += bytes(_align16(len(output)) - len(output))
    output += payload
    _ensure(len(output) <= MAX_INPUT_BYTES, "Standardized UnityFS exceeds supported file limit")
    struct.pack_into(">Q", output, size_offset, len(output))
    return bytes(output)


def _header_evidence(bundle: _Bundle) -> dict[str, Any]:
    return {"formatVersion": bundle.version, "playerVersion": bundle.player_version,
            "engineVersion": bundle.engine_version, "archiveFlags": bundle.flags,
            "blockInfoCompressedBytes": bundle.info_compressed,
            "blockInfoDecodedBytes": bundle.info_size, "payloadOffset": bundle.payload_offset,
            "blocks": [{"decodedBytes": u, "compressedBytes": c, "flags": f,
                        "codec": f & 63} for u, c, f in bundle.blocks]}


def standardize_bundle(data: bytes, *, compression: str = "lz4") -> tuple[bytes, dict[str, Any]]:
    """Return a standard UnityFS v8 copy and hashes; never modify source files.

    compression is "lz4" (default; fallback to none when larger) or "none".
    A successful copy proves container/node identity, not native game readiness.
    All malformed/unsupported inputs raise BundleCodecError without output.
    """
    _ensure(compression in ("lz4", "none"), "Output compression must be lz4 or none")
    source = _parse(data)
    output = _pack(source, 2 if compression == "lz4" else 0)
    verified = _parse(output)
    _ensure(source.raw == verified.raw and source.nodes == verified.nodes,
            "Standardization changed UnityFS node bytes, offsets, names or flags")
    _ensure((source.version, source.player_version, source.engine_version)
            == (verified.version, verified.player_version, verified.engine_version),
            "Standardization changed UnityFS version strings")
    evidence = {
        "schemaVersion": 1,
        "transformation": "unityfs-v8-ak-lz4-to-standard-container",
        "requestedCompression": compression,
        "sourceSha256": _sha256(data), "sourceBytes": len(data),
        "outputSha256": _sha256(output), "outputBytes": len(output),
        "decodedStreamBytes": len(source.raw), "decodedStreamSha256": _sha256(source.raw),
        "sourceHeader": _header_evidence(source), "outputHeader": _header_evidence(verified),
        "nodes": list(source.nodes), "nodeCount": len(source.nodes),
        "allNodeBytesPreserved": True, "allNodeOffsetsAndFlagsPreserved": True,
        "entireDecodedStreamPreserved": True, "unityVersionStringsPreserved": True,
        "nativeCompatibilityTested": False, "notAssetReserialization": True,
        "referenceSha256": REFERENCE_SHA256, "referenceCommit": REFERENCE_COMMIT,
        "limits": {"inputBytes": MAX_INPUT_BYTES, "decodedBytes": MAX_DECODED_BYTES,
                   "blockBytes": MAX_BLOCK_BYTES, "infoBytes": MAX_INFO_BYTES,
                   "blocks": MAX_BLOCKS, "nodes": MAX_NODES, "stringBytes": MAX_STRING_BYTES,
                   "nodeHashBytes": MAX_NODE_HASH_BYTES},
    }
    return output, evidence

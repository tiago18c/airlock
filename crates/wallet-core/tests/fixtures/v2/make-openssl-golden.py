#!/usr/bin/env python3
"""Makes openssl-ml-dsa-44.bin: a v2 transaction (SIMD-0759) with one
ML-DSA-44 fee payer, put together without Airlock's or the Solana SDK's code.

The key is OpenSSL's (3.5 or later) from the proposal's derivation, the
signature is OpenSSL's, and the address and the bytes are written out here.
wallet-core's tests (src/typed_tx_golden_tests.rs) read the file back and must agree with every byte of it.

    python3 make-openssl-golden.py

OpenSSL's signing is hedged, so each run writes another valid signature.
"""

import hashlib
import pathlib
import struct
import subprocess
import tempfile

SEED = bytes(range(32))
P = 2**255 - 19
D = -121665 * pow(121666, -1, P) % P


def on_curve(encoded: bytes) -> bool:
    """Whether 32 bytes decompress to a point of the Ed25519 curve."""
    y = (int.from_bytes(encoded, "little") & ((1 << 255) - 1)) % P
    u = (y * y - 1) % P
    v = (D * y * y + 1) % P
    x = u * pow(v, 3, P) * pow(u * pow(v, 7, P), (P - 5) // 8, P) % P
    return v * x * x % P in (u, P - u)


def run(*args: str) -> bytes:
    return subprocess.run(args, check=True, capture_output=True).stdout


with tempfile.TemporaryDirectory() as folder:
    folder = pathlib.Path(folder)
    # xi = sha256("solana-ml-dsa-44-key-derive-v1" || seed)
    xi = hashlib.sha256(b"solana-ml-dsa-44-key-derive-v1" + SEED).digest()
    key = folder / "key.pem"
    run("openssl", "genpkey", "-algorithm", "ML-DSA-44", "-pkeyopt", f"hexseed:{xi.hex()}", "-out", str(key))
    public_key = run("openssl", "pkey", "-in", str(key), "-pubout", "-outform", "DER")[-1312:]

    # The canonical bump: the largest whose address is off the curve.
    for bump in range(255, -1, -1):
        address = hashlib.sha256(
            b"typed-signer" + b"\x01" + hashlib.sha256(public_key).digest() + bytes([bump]) + bytes(32) + b"ProgramDerivedAddress"
        ).digest()
        if not on_curve(address):
            break

    message = (
        bytes([0x82])  # VersionByte
        + bytes([1, 0, 1])  # LegacyHeader
        + struct.pack("<I", 0b10111)  # TransactionConfigMask
        + bytes([0xAB]) * 32  # LifetimeSpecifier
        + bytes([1, 3])  # NumInstructions, NumAddresses
        + address + bytes([0xD0]) * 32 + bytes([0xB0]) * 32  # Addresses
        + struct.pack("<QII", 0x0102030405060708, 0x0A0B0C0D, 64 * 1024)  # ConfigValues
        + bytes([2, 2]) + struct.pack("<H", 5)  # InstructionHeaders
        + bytes([0, 1]) + bytes([0xDE, 0xAD, 0xBE, 0xEF, 0x01])  # InstructionPayloads
    )
    (folder / "message").write_bytes(message)
    # The context string of the signature is the signer's address.
    signature = run(
        "openssl", "pkeyutl", "-sign", "-inkey", str(key), "-rawin", "-in", str(folder / "message"),
        "-pkeyopt", f"hexcontext-string:{address.hex()}",
    )
    assert len(public_key) == 1312 and len(signature) == 2420

    # TypedSignature: scheme, bump, public_key, signature
    wire = message + bytes([0x01, bump]) + public_key + signature
    assert len(wire) == 165 + 3734
    pathlib.Path(__file__).with_name("openssl-ml-dsa-44.bin").write_bytes(wire)
    print("public key sha256", hashlib.sha256(public_key).hexdigest())
    print("address", address.hex(), "bump", bump)

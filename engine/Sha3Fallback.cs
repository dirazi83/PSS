// SHA3-256 fallback for hosts where .NET has none (macOS, Windows 10).
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Compiled into LibProsperoPkg by Directory.Build.targets. C# resolves a type in an
// enclosing namespace before one imported by `using`, so the library's calls to
// SHA3_256 and (in PFS.Compression) IncrementalHash bind here. No upstream file is
// edited. The operating system's implementation is used whenever it exists.

#nullable enable
using System;
using System.Buffers.Binary;
using System.IO;
using System.Numerics;
using Native = System.Security.Cryptography.SHA3_256;

namespace LibProsperoPkg
{
    public static class SHA3_256
    {
        private static readonly ulong[] RoundConstants =
        [
            0x0000000000000001, 0x0000000000008082, 0x800000000000808a, 0x8000000080008000,
            0x000000000000808b, 0x0000000080000001, 0x8000000080008081, 0x8000000000008009,
            0x000000000000008a, 0x0000000000000088, 0x0000000080008009, 0x000000008000000a,
            0x000000008000808b, 0x800000000000008b, 0x8000000000008089, 0x8000000000008003,
            0x8000000000008002, 0x8000000000000080, 0x000000000000800a, 0x800000008000000a,
            0x8000000080008081, 0x8000000000008080, 0x0000000080000001, 0x8000000080008008,
        ];

        private static readonly int[] Rotations =
            [1, 3, 6, 10, 15, 21, 28, 36, 45, 55, 2, 14, 27, 41, 56, 8, 25, 43, 62, 18, 39, 61, 20, 44];

        private static readonly int[] Lanes =
            [10, 7, 11, 17, 18, 3, 5, 16, 8, 21, 24, 4, 15, 23, 19, 13, 12, 2, 20, 14, 22, 9, 6, 1];

        private static readonly bool UseNative =
            Native.IsSupported && Environment.GetEnvironmentVariable("PS5PKG_MANAGED_SHA3") != "1";

        static SHA3_256()
        {
            // Known answers (FIPS 202): a wrong implementation must never build a package.
            Check([], "A7FFC6F8BF1ED76651C14756A061D662F580FF4DE43B49FA82D80A4B80F8434A");
            Check("abc"u8.ToArray(), "3A985DA74FE225B2045C172D6BD390BD855F086E3E9D525B46BFE24511431532");
            var longInput = new byte[200];
            Array.Fill(longInput, (byte)0xA3);
            Check(longInput, "79F38ADEC5C20307A98EF76E8324AFBFD46CFD81B22E3973C65FA1BD9DE31787");
            // The same input in uneven pieces, as the stream overload feeds it.
            var sponge = new Sponge();
            sponge.Append(longInput.AsSpan(0, 7));
            sponge.Append(longInput.AsSpan(7, 130));
            sponge.Append(longInput.AsSpan(137));
            var pieces = new byte[32];
            sponge.Finish(pieces);
            if (Convert.ToHexString(pieces) != "79F38ADEC5C20307A98EF76E8324AFBFD46CFD81B22E3973C65FA1BD9DE31787")
                throw new InvalidOperationException("the managed SHA3-256 failed its streaming self-test");
        }

        private static void Check(byte[] input, string expected)
        {
            var actual = new byte[32];
            Managed(input, actual);
            if (Convert.ToHexString(actual) != expected)
                throw new InvalidOperationException("the managed SHA3-256 failed its self-test");
        }

        public static bool IsSupported => true;

        public static string Implementation => UseNative ? "operating system" : "managed";

        public static byte[] HashData(ReadOnlySpan<byte> data)
        {
            var digest = new byte[32];
            HashData(data, digest);
            return digest;
        }

        public static int HashData(ReadOnlySpan<byte> data, Span<byte> destination)
        {
            if (UseNative) return Native.HashData(data, destination);
            if (destination.Length < 32) throw new ArgumentException("destination is too small", nameof(destination));
            Managed(data, destination);
            return 32;
        }

        public static byte[] HashData(Stream source)
        {
            if (UseNative) return Native.HashData(source);
            var sponge = new Sponge();
            var buffer = new byte[1 << 20];
            int read;
            while ((read = source.Read(buffer)) > 0) sponge.Append(buffer.AsSpan(0, read));
            var digest = new byte[32];
            sponge.Finish(digest);
            return digest;
        }

        private static void Managed(ReadOnlySpan<byte> data, Span<byte> destination)
        {
            var sponge = new Sponge();
            sponge.Append(data);
            sponge.Finish(destination);
        }

        private const int Rate = 136;

        private sealed class Sponge
        {
            private readonly ulong[] _state = new ulong[25];
            private readonly byte[] _pending = new byte[Rate];
            private int _filled;

            public void Append(ReadOnlySpan<byte> data)
            {
                if (_filled > 0)
                {
                    var take = Math.Min(Rate - _filled, data.Length);
                    data[..take].CopyTo(_pending.AsSpan(_filled));
                    _filled += take;
                    data = data[take..];
                    if (_filled < Rate) return;
                    Absorb(_state, _pending);
                    _filled = 0;
                }

                while (data.Length >= Rate)
                {
                    Absorb(_state, data[..Rate]);
                    data = data[Rate..];
                }

                data.CopyTo(_pending);
                _filled = data.Length;
            }

            public void Finish(Span<byte> destination)
            {
                _pending.AsSpan(_filled).Clear();
                _pending[_filled] = 0x06;
                _pending[Rate - 1] |= 0x80;
                Absorb(_state, _pending);
                for (var i = 0; i < 4; i++)
                    BinaryPrimitives.WriteUInt64LittleEndian(destination[(i * 8)..], _state[i]);
            }
        }

        private static void Absorb(Span<ulong> s, ReadOnlySpan<byte> block)
        {
            for (var i = 0; i < block.Length / 8; i++)
                s[i] ^= BinaryPrimitives.ReadUInt64LittleEndian(block[(i * 8)..]);

            Span<ulong> c = stackalloc ulong[5];
            foreach (var constant in RoundConstants)
            {
                for (var i = 0; i < 5; i++)
                    c[i] = s[i] ^ s[i + 5] ^ s[i + 10] ^ s[i + 15] ^ s[i + 20];
                for (var i = 0; i < 5; i++)
                {
                    var t = c[(i + 4) % 5] ^ BitOperations.RotateLeft(c[(i + 1) % 5], 1);
                    for (var j = 0; j < 25; j += 5) s[j + i] ^= t;
                }

                var current = s[1];
                for (var i = 0; i < 24; i++)
                {
                    var lane = Lanes[i];
                    var next = s[lane];
                    s[lane] = BitOperations.RotateLeft(current, Rotations[i]);
                    current = next;
                }

                for (var j = 0; j < 25; j += 5)
                {
                    for (var i = 0; i < 5; i++) c[i] = s[j + i];
                    for (var i = 0; i < 5; i++) s[j + i] = c[i] ^ (~c[(i + 1) % 5] & c[(i + 2) % 5]);
                }

                s[0] ^= constant;
            }
        }
    }
}

namespace LibProsperoPkg.PFS.Compression
{
    /// <summary>The one incremental use in the library is a short SHA3-256 over a few sections.</summary>
    internal sealed class IncrementalHash : IDisposable
    {
        private readonly MemoryStream _data = new();

        public static IncrementalHash CreateHash(System.Security.Cryptography.HashAlgorithmName name) =>
            name == System.Security.Cryptography.HashAlgorithmName.SHA3_256
                ? new IncrementalHash()
                : throw new NotSupportedException($"only SHA3-256 is expected here, not {name.Name}");

        public void AppendData(ReadOnlySpan<byte> data) => _data.Write(data);

        public byte[] GetHashAndReset()
        {
            var digest = LibProsperoPkg.SHA3_256.HashData(_data.GetBuffer().AsSpan(0, (int)_data.Length));
            _data.SetLength(0);
            return digest;
        }

        public void Dispose() => _data.Dispose();
    }
}

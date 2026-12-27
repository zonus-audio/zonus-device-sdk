// The C++ app's BS.1770 meter (zonus `sdk/dsp/LoudnessMeter`) on the signals `zonus-dsp`'s test
// replays: each case's six readings as float bits every 10 blocks and at the end. Built and run by
// scripts/loudness-reference.sh against a zonus checkout; the output is committed.

#include "dsp/LoudnessMeter.h"

#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <vector>

namespace
{
    struct Lcg
    {
        uint32_t s = 0x2545F491u;
        float next() { s = s * 1664525u + 1013904223u; return (float) (s >> 8) / 16777216.0f * 2.0f - 1.0f; }
    };

    float sine (double amp, double hz, int64_t n, double sr)
    {
        return (float) (amp * std::sin (6.283185307179586 * hz * (double) n / sr));
    }

    uint32_t bits (float f) { uint32_t u; std::memcpy (&u, &f, 4); return u; }

    void report (const char* name, int block, const daw::dsp::LoudnessMeter& m)
    {
        std::printf ("%s %d %08x %08x %08x %08x %08x %08x\n", name, block,
                     bits (m.getMomentaryLufs()), bits (m.getShortTermLufs()), bits (m.getIntegratedLufs()),
                     bits (m.getMaxMomentary()), bits (m.getMaxShortTerm()), bits (m.getLoudnessRange()));
    }

    // One case: `gen (n, ch)` is channel `ch`'s sample at frame `n` (called in frame, then channel,
    // order); `resetAt` (in frames) calls resetIntegrated before the block that starts there.
    template <typename Gen>
    void run (const char* name, double sr, int channels, int block, int64_t frames, Gen gen, int64_t resetAt = -1)
    {
        daw::dsp::LoudnessMeter m;
        m.prepare (sr);
        std::vector<std::vector<float>> buf ((size_t) channels, std::vector<float> ((size_t) block));
        std::vector<const float*> ptr ((size_t) channels);
        int b = 0;
        for (int64_t start = 0; start < frames; start += block, ++b)
        {
            const int n = (int) std::min<int64_t> (block, frames - start);
            for (int i = 0; i < n; ++i)
                for (int c = 0; c < channels; ++c)
                    buf[(size_t) c][(size_t) i] = gen (start + i, c);
            for (int c = 0; c < channels; ++c) ptr[(size_t) c] = buf[(size_t) c].data();
            if (resetAt >= 0 && start == resetAt) m.resetIntegrated();
            m.process (ptr.data(), channels, n);
            if (b % 10 == 9) report (name, b, m);
        }
        report (name, b, m);
    }
}

int main()
{
    run ("sine-1k", 48000.0, 2, 512, 48000 * 5, [] (int64_t n, int) { return sine (0.5, 1000.0, n, 48000.0); });

    {
        Lcg r;
        const float levels[] = { 0.5f, 0.05f, 0.3f, 0.01f, 0.4f };
        run ("steps", 48000.0, 2, 333, 48000 * 10,
             [&] (int64_t n, int) { return levels[(n / 96000) % 5] * r.next(); });
    }

    run ("gate", 48000.0, 2, 480, 48000 * 7, [] (int64_t n, int c)
    {
        if (n < 48000 * 3) return 0.0f;
        const float s = sine (0.25, 440.0, n, 48000.0);
        return c == 0 ? s : 0.5f * s;
    });

    run ("mono-44k", 44100.0, 1, 441, 44100 * 4, [] (int64_t n, int) { return sine (0.3, 997.0, n, 44100.0); });

    {
        Lcg r;
        const float levels[] = { 0.5f, 0.05f, 0.3f, 0.01f, 0.4f };
        run ("reset", 48000.0, 2, 512, 48000 * 8, [&] (int64_t n, int)
        {
            if (n < 48000 * 4) return levels[(n / 96000) % 5] * r.next();
            return sine (0.2, 220.0, n, 48000.0);
        }, 48000 * 4 - (48000 * 4) % 512);
    }
    return 0;
}

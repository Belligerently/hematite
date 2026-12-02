// SPDX-License-Identifier: GPL-3.0-or-later
// XAudio2: engine, mastering and source voices, buffer callbacks,
// resampling (44.1 kHz into the 48 kHz master) and voice state.
#define COBJMACROS
#include <windows.h>
#include <xaudio2.h>
#include <math.h>
#include <stdio.h>

static int failures;
#define CHECK(c) do { if (c) printf("ok   %s\n", #c); else { printf("FAIL %s (line %d)\n", #c, __LINE__); failures++; } } while (0)

/* A voice callback: counts events, signals when the stream ends. */
typedef struct {
    IXAudio2VoiceCallback iface;
    volatile LONG pass_start, buffer_start, buffer_end, stream_end;
    volatile LONG last_context;
    HANDLE done;
} Callback;

static void WINAPI on_pass_start(IXAudio2VoiceCallback *This, UINT32 bytes) {
    (void)bytes;
    InterlockedIncrement(&((Callback *)This)->pass_start);
}
static void WINAPI on_pass_end(IXAudio2VoiceCallback *This) { (void)This; }
static void WINAPI on_stream_end(IXAudio2VoiceCallback *This) {
    Callback *c = (Callback *)This;
    InterlockedIncrement(&c->stream_end);
    SetEvent(c->done);
}
static void WINAPI on_buffer_start(IXAudio2VoiceCallback *This, void *ctx) {
    (void)ctx;
    InterlockedIncrement(&((Callback *)This)->buffer_start);
}
static void WINAPI on_buffer_end(IXAudio2VoiceCallback *This, void *ctx) {
    Callback *c = (Callback *)This;
    c->last_context = (LONG)(INT_PTR)ctx;
    InterlockedIncrement(&c->buffer_end);
}
static void WINAPI on_loop_end(IXAudio2VoiceCallback *This, void *ctx) { (void)This; (void)ctx; }
static void WINAPI on_voice_error(IXAudio2VoiceCallback *This, void *ctx, HRESULT hr) { (void)This; (void)ctx; (void)hr; }

static IXAudio2VoiceCallbackVtbl callback_vtbl = {
    on_pass_start, on_pass_end, on_stream_end, on_buffer_start, on_buffer_end, on_loop_end, on_voice_error,
};

#define RATE 44100
#define FRAMES (RATE / 10) /* 100 ms per buffer */
static short tone[2][FRAMES];

int main(void) {
    IXAudio2 *xa = NULL;
    CHECK(SUCCEEDED(XAudio2Create(&xa, 0, XAUDIO2_DEFAULT_PROCESSOR)) && xa);

    IXAudio2MasteringVoice *master = NULL;
    CHECK(SUCCEEDED(IXAudio2_CreateMasteringVoice(xa, &master, 0, 0, 0, NULL, NULL, AudioCategory_GameEffects)));
    DWORD mask = 0;
    IXAudio2MasteringVoice_GetChannelMask(master, &mask);
    CHECK(mask == 3);
    XAUDIO2_VOICE_DETAILS details;
    IXAudio2MasteringVoice_GetVoiceDetails(master, &details);
    CHECK(details.InputChannels == 2 && details.InputSampleRate == 48000);

    for (int i = 0; i < FRAMES; i++) {
        tone[0][i] = (short)(8000 * sin(i * 2 * 3.14159265 * 440 / RATE));
        tone[1][i] = tone[0][i];
    }
    WAVEFORMATEX fmt = {WAVE_FORMAT_PCM, 1, RATE, RATE * 2, 2, 16, 0};
    Callback cb = {{&callback_vtbl}, 0, 0, 0, 0, 0, CreateEventW(NULL, TRUE, FALSE, NULL)};
    IXAudio2SourceVoice *src = NULL;
    CHECK(SUCCEEDED(IXAudio2_CreateSourceVoice(xa, &src, &fmt, 0, 2.0f, &cb.iface, NULL, NULL)) && src);

    XAUDIO2_BUFFER b1 = {0, sizeof(tone[0]), (const BYTE *)tone[0], 0, 0, 0, 0, 0, (void *)1};
    XAUDIO2_BUFFER b2 = {XAUDIO2_END_OF_STREAM, sizeof(tone[1]), (const BYTE *)tone[1], 0, 0, 0, 0, 0, (void *)2};
    CHECK(SUCCEEDED(IXAudio2SourceVoice_SubmitSourceBuffer(src, &b1, NULL)));
    CHECK(SUCCEEDED(IXAudio2SourceVoice_SubmitSourceBuffer(src, &b2, NULL)));
    XAUDIO2_VOICE_STATE st;
    IXAudio2SourceVoice_GetState(src, &st, 0);
    CHECK(st.BuffersQueued == 2 && st.pCurrentBufferContext == (void *)1);

    CHECK(SUCCEEDED(IXAudio2SourceVoice_SetVolume(src, 0.5f, XAUDIO2_COMMIT_NOW)));
    float vol = 0;
    IXAudio2SourceVoice_GetVolume(src, &vol);
    CHECK(vol == 0.5f);

    CHECK(SUCCEEDED(IXAudio2SourceVoice_Start(src, 0, XAUDIO2_COMMIT_NOW)));
    DWORD w = WaitForSingleObject(cb.done, 3000);
    CHECK(w == WAIT_OBJECT_0);
    CHECK(cb.buffer_start == 2 && cb.buffer_end == 2 && cb.stream_end == 1);
    CHECK(cb.last_context == 2);
    CHECK(cb.pass_start > 0);

    IXAudio2SourceVoice_GetState(src, &st, 0);
    /* 2 x 4410 frames at 44.1 kHz = 9600 frames at 48 kHz (within a frame). */
    CHECK(st.BuffersQueued == 0);
    CHECK(st.SamplesPlayed >= 9598 && st.SamplesPlayed <= 9602);
    printf("samples played: %llu\n", (unsigned long long)st.SamplesPlayed);

    IXAudio2SourceVoice_DestroyVoice(src);
    IXAudio2MasteringVoice_DestroyVoice(master);
    IXAudio2_Release(xa);

    if (failures) {
        printf("%d checks failed\n", failures);
        return 1;
    }
    printf("all checks passed\n");
    return 0;
}

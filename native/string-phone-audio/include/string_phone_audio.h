// String's decoder for String for iPhone: a song read at 48 kHz stereo (float, interleaved), gapless.
#pragma once
#include <stdbool.h>
#include <stdint.h>

typedef struct SpaStream SpaStream;

// Opens the song at path (UTF-8). NULL when it can't be played; spa_last_error says why.
SpaStream *spa_open(const char *path);
// The song's exact length in frames at 48 kHz; 0 when the file doesn't say.
uint64_t spa_frames(const SpaStream *s);
// Reads up to frames frames into out (room for frames * 2 floats); 0 at the end or on a failure.
uint32_t spa_read(SpaStream *s, float *out, uint32_t frames);
// Moves to frame (at 48 kHz); false when the song can't seek there.
bool spa_seek(SpaStream *s, uint64_t frame);
// Closes the song.
void spa_close(SpaStream *s);
// Why the last call on this thread failed, or "". Valid until the next call on this thread.
const char *spa_last_error(void);

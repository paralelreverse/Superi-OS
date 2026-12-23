# Whisper listens twice when it has to find out the language: once for the language, once for the words.
# One time is enough, and with the shortened length of the recording for both.
f=$1/src/whisper.cpp
sed -i -e 's|^    // auto-detect language if not specified$|    bool heard = false;\n&|' \
  -e 's|^        const auto lang_id = whisper_lang_auto_detect_internal(ctx, state, 0, params.n_threads|        state->exp_n_audio_ctx = std::min(params.audio_ctx, whisper_n_audio_ctx(ctx));\n        heard = true;\n&|' \
  -e 's|^        if (!whisper_encode_internal(\*ctx, \*state, seek, params.n_threads|        if (!(heard \&\& seek == 0) \&\& !whisper_encode_internal(*ctx, *state, seek, params.n_threads|' "$f"
test "$(grep -c 'heard' "$f")" = 3

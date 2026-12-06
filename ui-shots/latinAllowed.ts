/**
 * Latin words that may stand in a Russian or Ukrainian text (card 108). Each entry has a reason.
 * Matched against one whole word. Not for English phrases: those must be translated.
 */
export const LATIN_ALLOWED: RegExp[] = [
  // Names of services, companies and programs.
  /^(v2t|YouTube|Gemini|Google|Whisper|OpenAI|Groq|Deepgram|AssemblyAI|ElevenLabs|Anthropic|Claude|Ollama|Hugging|Face|HuggingFace|GigaAM|ffmpeg|yt-dlp|Chrome|Edge|Firefox|Safari|Brave|Opera|Vivaldi|Windows|macOS|Mac|Linux|Telegram|TikTok|Vimeo|Docker|GitHub|Swagger|Zoom|Teams|Slack|Discord|Notion|Obsidian|Excel|PDF|Microsoft|Apple|Nvidia|NVIDIA|CUDA|Vulkan|Chromium|Deno|Node|Python|Bun|AI|Flash|Lite|Pro)$/i,
  // File formats, extensions and technical terms that have no word of their own.
  /^(PDF|DOCX?|TXT|MD|SRT|VTT|JSON|CSV|HTML|MP3|MP4|MKV|MOV|AVI|WAV|M4A|FLAC|OGG|OPUS|AAC|WEBM|WEBP|PNG|JPE?G|GIF|BMP|TIFF?|HEIC|URL|URI|HTTPS?|API|REST|MCP|CLI|GPU|CPU|RAM|OCR|ASR|LLM|TLS|SSL|IP|ID|DNS|VPN|OS|UI|GB|MB|KB|MHz|GHz|kHz|Hz|fps|ms|px|ffprobe|localhost|webhook|Bearer|Authorization|API\.md)$/,
  // Names of formats, settings values and commands that a person types or sees on disk, not words to translate.
  /^(txt|srt|vtt|WebVTT|Markdown|FDD|ADO|ISO|ggml|GGML|bin|venv|pyannote|tinydiarize|diarize|WASM|Transformers\.js|JS|EJS|JavaScript|DLLs?|PATH|brew|apt|sudo|dnf|yay|AUR|git|zip|xattr|dr|GPL|MIT|BtbN|FFmpeg-Builds|DPAPI|cuBLAS|Homebrew|Ubuntu|Debian|Fedora|Arch|AMD|Intel|Scripts|Tauri|MiB|POST|Castbox|ru|uk|en|de|fr|pl|Studio|AIza|Vision|Lite|Flash|Flash-Lite)$/,
  // Words of commands, file paths and web addresses written as they are typed (`brew install`, `tools/diarize`, `/audio/transcriptions`).
  /^(which|main|install|tools|models|settings|tokens|audio|transcriptions|text|medium|turbo|ZIP|OK|bestaudio|https?|Credential|Manager|Keychain|Secret|Service)$/,
  // The label that is written into a transcript ("Person 1"), and the loanword for browser cookie files.
  /^(ok|OK|Person|cookie|cookies|Cookies|English|Auto|issue)$/,
  // Compound names: Whisper-medium, a language tag such as en-US.
  /^(Whisper-\w+|[a-z]{2}-[A-Z]{2})$/,
  // Model and version names: contain digits or dots, e.g. whisper-1, gemini-3.1-flash, v2.0, hf_xxx.
  /\d|^[a-z]+[-_.][a-z0-9-_.]+$/,
  // Letters of keyboard shortcuts.
  /^(Ctrl|Shift|Alt|Esc|Enter|Tab|Cmd|F\d+|[A-Z])$/,
];

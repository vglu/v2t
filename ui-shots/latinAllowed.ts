/**
 * Latin words that may stand in a Russian or Ukrainian text (card 108). Each entry has a reason.
 * Matched against one whole word. Not for English phrases: those must be translated.
 *
 * Ordinary English words (install, main, settings, text, audio, models, tools, which, issue,
 * English, Auto, Person, Service, Secret, Manager, Pro, Lite, Flash, Studio, Scripts, medium, turbo …)
 * are NOT in the general list. Where a text truly needs one, it is allowed for that key only
 * (`LATIN_ALLOWED_BY_KEY`) or as a fixed phrase (`LATIN_ALLOWED_PHRASES`), each with its reason.
 */
export const LATIN_ALLOWED: RegExp[] = [
  // Names of services, companies and programs.
  /^(v2t|YouTube|Gemini|Google|Whisper|OpenAI|Groq|Deepgram|AssemblyAI|ElevenLabs|Anthropic|Claude|Ollama|Hugging|Face|HuggingFace|GigaAM|ffmpeg|yt-dlp|Chrome|Edge|Firefox|Safari|Brave|Opera|Vivaldi|Windows|macOS|Mac|Linux|Telegram|TikTok|Vimeo|Docker|GitHub|Swagger|Zoom|Teams|Slack|Discord|Notion|Obsidian|Excel|Microsoft|Apple|Nvidia|NVIDIA|CUDA|Vulkan|Chromium|Deno|Node|Python|Bun|Tauri|Homebrew|Ubuntu|Debian|Fedora|Arch|AMD|Intel|pyannote|tinydiarize|Transformers\.js|JavaScript|Castbox|BtbN|FFmpeg-Builds)$/i,
  // File formats, extensions and technical terms that have no word of their own.
  /^(PDF|DOCX?|TXT|MD|SRT|VTT|JSON|CSV|HTML|MP3|MP4|MKV|MOV|AVI|WAV|M4A|FLAC|OGG|OPUS|AAC|WEBM|WEBP|PNG|JPE?G|GIF|BMP|TIFF?|HEIC|URL|URI|HTTPS?|API|REST|MCP|CLI|GPU|CPU|RAM|OCR|ASR|LLM|TLS|SSL|IP|ID|DNS|VPN|OS|UI|AI|GB|MB|KB|MiB|MHz|GHz|kHz|Hz|fps|ms|px|ffprobe|localhost|webhook|Bearer|Authorization|WASM|JS|EJS|DLLs?|PATH|FDD|ADO|ISO|GPL|MIT|DPAPI|cuBLAS|GGML|ggml|WebVTT|Markdown|POST|txt|srt|vtt|json|OK|ok)$/,
  // Names of shells and package tools whose commands the person copies and types as they are.
  /^(brew|apt|sudo|dnf|yay|AUR|git|zip|xattr|venv|bin|dr)$/,
  // The browser cookie loanword and language codes.
  /^(cookie|cookies|Cookies|ru|uk|en|de|fr|pl)$/,
  // Technical tokens, exactly (names of models, formats, addresses): see the list below.
  // Letters of keyboard shortcuts.
  /^(Ctrl|Shift|Alt|Esc|Enter|Tab|Cmd|F\d+|[A-Z])$/,
];

/**
 * Technical tokens written exactly as they are typed or shown on disk: names of models, versions,
 * formats, addresses and compound names. Whole-word matches only; no pattern, so that an ordinary
 * hyphenated or numbered English phrase does not pass.
 */
export const LATIN_TECH_TOKENS: ReadonlySet<string> = new Set([
  // Files and programs as named on disk.
  "API.md", "whisper-cli", "whisper-cli.exe", "whisper.cpp", "whisper-cpp", "whisper-bin-x64.zip",
  "yt-dlp.exe", "ffmpeg.exe", "yt-dlp_macos", "ffmpeg-static", "v2t.exe", "settings.json",
  "requirements.txt", "run_diarize.py", "info.json", "broken_links.txt", "brief.md", "brief.pdf",
  "brief.json", "fdd.md", "fdd.pdf", "fdd.brief.json", "com.apple.quarantine", "cookies-from-browser",
  // Names of models and of what they are written in.
  "whisper-1", "large-v3", "ggml-small.en-tdrz", "speaker-diarization-3.1", "gemini-3.1-flash-lite",
  "gemini-3.1-flash", "gemini-2.5-flash", "Whisper-medium",
  // The files of the models as the section of components names them (card 115).
  "ggml-large-v3-turbo.bin", "ggml-large-v3-turbo-q8_0.bin", "ggml-large-v3-turbo-q5_0.bin",
  "ggml-large-v3-q5_0.bin", "ggml-large-v3.bin", "ggml-medium-q5_0.bin", "ggml-medium.bin",
  "ggml-small-q5_1.bin", "ggml-small.bin", "ggml-small.en-tdrz.bin", "ggml-base-q5_1.bin",
  "ggml-base.bin", "ggml-tiny-q5_1.bin", "ggml-tiny.bin", "Silero",
  // The version of the pinned ffmpeg build.
  "n9.1-10",
  // Addresses and paths as typed.
  "youtube.com", "tiktok.com", "huggingface.co", "github.com", "ggml-org", "tools/diarize", "huggingface.co/settings/tokens",
  "ggml-org/whisper.cpp", "audio/transcriptions", "/audio/transcriptions", "tools/diarize/requirements.txt",
  "tools/diarize/run_diarize.py", "pyannote/speaker-diarization-3.1", "BtbN/FFmpeg-Builds", "bestaudio",
  // The list of libraries as the file is named beside the program (card 118).
  "licenses/THIRD-PARTY.md",
  // Formats, checksums, encodings, language tags, protocol names.
  "mp3", "mp4", "m4a", "SHA-1", "UTF-8", "ZIP", "en-US", "http", "https",
]);

/**
 * Fixed phrases cut out of a text before its words are checked. Each is a name or a label that
 * the program itself writes.
 */
export const LATIN_ALLOWED_PHRASES: Array<[RegExp, string]> = [
  [/Person\s+\d+(\s*[/,]\s*\d+)*/g, "the label «Person 1», «Person 2» that the program writes into a text with speakers"],
  [/Gemini(\s+\d(\.\d)?)?\s+(Flash-Lite|Flash|Vision)/g, "names of Google's models and of the mode that uses them"],
  [/Google\s+AI\s+Studio/g, "the name of a Google service"],
];

/**
 * Exceptions for one key only: [catalog key, the words allowed there, the reason].
 * The key is `<file>.<path>` of the catalog, for example `settings.speakers.example`.
 */
export const LATIN_ALLOWED_BY_KEY: Array<[RegExp, RegExp, string]> = [
  [/^settings\.local_whisper\.(step1_hint|linux_li_ubuntu|linux_li_fedora|linux_li_arch)$|^onboarding\.local_step\.(intro|linux_li_ubuntu|linux_li_fedora|linux_li_arch)$/, /^(which|main|install)$/, "a shell command typed as it is («which whisper-cli», «brew install whisper-cpp»); «main» is the old file name of the program"],
  [/^settings\.browser_whisper\.large_model_clamped$|^settings\.browser_whisper\.model_size_hint$/, /^(medium|turbo)$/, "names of Whisper models, as the model list shows them"],
  [/^settings\.cloud\.credential_store_hint$/, /^(Credential|Manager|Keychain|Secret|Service)$/, "names of the operating system's stores, as the systems call them"],
  [/^settings\.cloud\.where_key_body_provider$/, /^text$/, "the name of the JSON field «text» that the service returns (inside <code>)"],
  [/^settings\.local_whisper\.models_dir_placeholder_default$/, /^models$/, "the name of a folder as it is created on the disk"],
];

export function isLatinAllowed(word: string): boolean {
  if (LATIN_TECH_TOKENS.has(word) || LATIN_ALLOWED.some((re) => re.test(word))) return true;
  // «Windows/Linux», «srt/.vtt»: every part must be allowed on its own.
  return word.includes("/") && word.split("/").every((p) => p === "" || isLatinAllowed(p.replace(/^\./, "")));
}

export function stripAllowedPhrases(text: string): string {
  return LATIN_ALLOWED_PHRASES.reduce((acc, [re]) => acc.replace(re, " "), text);
}

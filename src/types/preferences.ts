/** Optional field the settings screen is asked to show. */
export type PrefsFocus =
  | "output-dir"
  | "whisper-model"
  | "api-credentials"
  | "ffmpeg"
  | "yt-dlp"
  | "api-server"
  | null;

export type PrefsTarget = {
  focus?: PrefsFocus;
};

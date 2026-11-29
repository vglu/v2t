//! How a source (the address) enters a yt-dlp command line.
//!
//! A source is outside data (REST, the interface, a stored queue). yt-dlp reads
//! any argument that starts with `-` as an option unless it follows `--`.

/// Whether yt-dlp may read its own configuration files during a request.
///
/// Every command line for a source needs this value, so a request cannot be
/// built without deciding it. It comes from the settings
/// (`AppSettings::yt_dlp_config_files`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum YtDlpConfigFiles {
    Ignore,
    Read,
}

impl YtDlpConfigFiles {
    /// From the stored "ignore yt-dlp configuration files" setting.
    pub(crate) fn from_ignore_setting(ignore: bool) -> Self {
        if ignore {
            Self::Ignore
        } else {
            Self::Read
        }
    }
}

/// Arguments of one yt-dlp request for a source: the options (with
/// `--ignore-config` unless config files may be read), then `--`, then the source
/// and nothing else.
///
/// The yt-dlp runners in `pipeline` accept only this type, and
/// [`YtDlpArgs::for_source`] is the only way to make it. It cannot be changed
/// afterwards, so no option can land behind the source.
#[derive(Debug)]
pub(crate) struct YtDlpArgs(Vec<String>);

impl YtDlpArgs {
    pub(crate) fn for_source(
        mut options: Vec<String>,
        config_files: YtDlpConfigFiles,
        source: &str,
    ) -> Self {
        if config_files == YtDlpConfigFiles::Ignore {
            // yt-dlp README, CONFIGURATION: "You can use `--ignore-config` if you
            // want to disable all configuration files for a particular yt-dlp run."
            options.push("--ignore-config".to_string());
        }
        options.push("--".to_string());
        options.push(source.to_string());
        Self(options)
    }
}

impl std::ops::Deref for YtDlpArgs {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.0
    }
}

/// Refuses a URL source that looks like an option: no address starts with `-`.
/// Local files (`source_kind` other than `url`) may have such names.
pub(crate) fn check_url_source(source: &str, source_kind: &str) -> Result<(), String> {
    if source_kind == "url" && source.trim_start().starts_with('-') {
        return Err("source is not a URL: a link must not start with '-'".to_string());
    }
    Ok(())
}

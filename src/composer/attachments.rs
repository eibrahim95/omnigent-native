//! The draft's attachments, apart from any view: which files can be
//! attached and how large each may be (`lib/attachments.ts`), what a tile
//! says about its file (`ComposerAttachments.tsx`), and where each one
//! stands on its way to the server.

use std::path::PathBuf;
use std::sync::Arc;

use rust_i18n::t;

use crate::server::wire::{InputBlock, UploadedFile};

/// What kind of file an attachment is, which sets its size cap
/// (`AttachmentCategory`, `attachments.ts:28-45`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Image,
    Pdf,
    Text,
    /// Archives, Office documents, databases and videos, which only a
    /// native coding agent opens from its file system.
    File,
}

impl Category {
    /// The cap in megabytes (`ATTACHMENT_SIZE_LIMITS_MB`, `attachments.ts:28-33`).
    fn limit_mb(self) -> u64 {
        match self {
            Self::Image | Self::File => 50,
            Self::Pdf => 20,
            Self::Text => 10,
        }
    }
}

/// Images the server shrinks under the model's limit, which alone get the
/// large image cap (`COMPRESSIBLE_IMAGE_MIMES`, `attachments.ts:37`).
const COMPRESSIBLE_IMAGES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];

/// The cap of the other images, such as SVG (`UNCOMPRESSED_IMAGE_LIMIT_MB`).
const UNCOMPRESSED_IMAGE_LIMIT_MB: u64 = 5;

/// Text-bearing types outside `text/*` (`TEXT_LIKE_APPLICATION_MIMES`).
const TEXT_LIKE_APPLICATION: [&str; 5] = [
    "application/json",
    "application/javascript",
    "application/jsonl",
    "application/x-ndjson",
    "application/x-ipynb+json",
];

/// Text and code files told by their extension (`TEXT_CODE_EXTENSIONS`,
/// `attachments.ts:84-153`).
const TEXT_CODE_EXTENSIONS: [&str; 66] = [
    "txt",
    "log",
    "md",
    "markdown",
    "csv",
    "tsv",
    "json",
    "jsonl",
    "ndjson",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "env",
    "lock",
    "proto",
    "graphql",
    "gql",
    "html",
    "htm",
    "xml",
    "css",
    "js",
    "jsx",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "py",
    "rb",
    "go",
    "rs",
    "java",
    "kt",
    "scala",
    "swift",
    "c",
    "h",
    "cc",
    "cpp",
    "hpp",
    "cs",
    "php",
    "pl",
    "r",
    "jl",
    "lua",
    "ex",
    "exs",
    "erl",
    "hs",
    "clj",
    "dart",
    "vue",
    "svelte",
    "sh",
    "bash",
    "zsh",
    "fish",
    "sql",
    "tf",
    "hcl",
    "gradle",
    "dockerfile",
    "ipynb",
];

/// The files only a native coding agent takes, by extension: the v0.24.0
/// server's policy (`filesystem_attachments` in `GET /v1/info`, the same as
/// `DEFAULT_FILESYSTEM_ATTACHMENT_EXTENSIONS`, `attachments.ts:158-169`).
const FILESYSTEM_EXTENSIONS: [&str; 10] = [
    "zip", "docx", "xlsx", "pptx", "db", "sqlite", "sqlite3", "mp4", "mov", "webm",
];

/// The name an unnamed clipboard image gets: `image.png`, as
/// `attachmentFilename` names it (`attachments.ts:56-58`), with the
/// extension of the image's own format when the clipboard holds another.
fn pasted_image_name(mime: &str) -> String {
    let extension = match mime {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/svg+xml" => "svg",
        "image/x-icon" => "ico",
        _ => "png",
    };
    format!("image.{extension}")
}

/// Where an attachment's bytes are: a file on disk, or a pasted image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Path(PathBuf),
    Bytes(Arc<[u8]>),
}

impl Source {
    /// The bytes to upload. Reads the file, so call it off the main thread.
    pub fn read(&self) -> std::io::Result<Vec<u8>> {
        match self {
            Self::Path(path) => std::fs::read(path),
            Self::Bytes(bytes) => Ok(bytes.to_vec()),
        }
    }
}

/// A file offered to the draft, before the checks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub name: String,
    /// The type a browser would give it, from its extension.
    pub mime: String,
    pub size: u64,
    pub source: Source,
}

impl Candidate {
    /// The file at `path`, as a picker or a drop names it. A folder, or a
    /// file that cannot be read, has no type, so the checks refuse it.
    pub fn from_path(path: PathBuf) -> Self {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let file = std::fs::metadata(&path).ok().filter(|meta| meta.is_file());
        Self {
            mime: match file {
                Some(_) => mime_for(&name).to_owned(),
                None => String::new(),
            },
            size: file.map_or(0, |meta| meta.len()),
            name,
            source: Source::Path(path),
        }
    }

    /// A pasted image of type `mime`.
    pub fn pasted_image(mime: &str, bytes: Vec<u8>) -> Self {
        Self {
            name: pasted_image_name(mime),
            mime: mime.to_owned(),
            size: bytes.len() as u64,
            source: Source::Bytes(bytes.into()),
        }
    }

    /// What kind of file it is, or `None` when it cannot be attached
    /// (`classifyAttachment`, `attachments.ts:200-224`, with the server's
    /// default policy).
    pub fn category(&self) -> Option<Category> {
        let extension = extension_of(&self.name);
        if FILESYSTEM_EXTENSIONS.contains(&extension.as_str()) {
            return (!self.mime.is_empty()).then_some(Category::File);
        }
        if self.mime.starts_with("image/") {
            Some(Category::Image)
        } else if self.mime == "application/pdf" || (!self.mime.is_empty() && extension == "pdf") {
            Some(Category::Pdf)
        } else if self.mime.starts_with("text/")
            || TEXT_LIKE_APPLICATION.contains(&self.mime.as_str())
            || (!self.mime.is_empty() && TEXT_CODE_EXTENSIONS.contains(&extension.as_str()))
        {
            Some(Category::Text)
        } else {
            None
        }
    }

    /// Whether it may be attached: a supported type within its cap
    /// (`validateAttachments`, `attachments.ts:250-286`).
    pub fn check(&self) -> Result<Category, Rejection> {
        let Some(category) = self.category() else {
            return Err(Rejection::Unsupported {
                name: self.display_name(),
            });
        };
        let limit_mb =
            if category == Category::Image && !COMPRESSIBLE_IMAGES.contains(&self.mime.as_str()) {
                UNCOMPRESSED_IMAGE_LIMIT_MB
            } else {
                category.limit_mb()
            };
        if self.size > limit_mb * 1024 * 1024 {
            return Err(Rejection::TooLarge {
                name: self.display_name(),
                category,
                limit_mb,
            });
        }
        Ok(category)
    }

    fn display_name(&self) -> String {
        if self.name.is_empty() {
            t!("composer.unnamed_file").to_string()
        } else {
            self.name.clone()
        }
    }
}

/// Why a file was not attached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Rejection {
    Unsupported {
        name: String,
    },
    TooLarge {
        name: String,
        category: Category,
        limit_mb: u64,
    },
}

/// Where an attachment stands on its way to the server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Upload {
    /// Not sent yet.
    Pending,
    Uploading,
    /// The server stored it under `file_id`, as `filename`.
    Uploaded {
        file_id: String,
        filename: String,
    },
    /// The upload failed, for this reason.
    Failed(String),
}

/// One file of the draft.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attachment {
    /// Names the attachment in the draft for as long as it stays there.
    pub key: u64,
    pub name: String,
    pub mime: String,
    pub size: u64,
    pub source: Source,
    pub upload: Upload,
}

impl Attachment {
    pub fn new(key: u64, candidate: Candidate) -> Self {
        Self {
            key,
            name: candidate.name,
            mime: candidate.mime,
            size: candidate.size,
            source: candidate.source,
            upload: Upload::Pending,
        }
    }

    /// Shown as a thumbnail and sent as `input_image`.
    pub fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }

    /// Whether Send still has to upload it.
    pub fn needs_upload(&self) -> bool {
        !matches!(self.upload, Upload::Uploaded { .. })
    }

    /// Records the server's answer to its upload.
    pub fn uploaded(&mut self, file: &UploadedFile) {
        self.upload = Upload::Uploaded {
            file_id: file.id.clone(),
            filename: file.filename().to_owned(),
        };
    }

    /// The block that names it in the message, once uploaded.
    pub fn block(&self) -> Option<InputBlock> {
        let Upload::Uploaded { file_id, filename } = &self.upload else {
            return None;
        };
        let (file_id, filename) = (file_id.clone(), filename.clone());
        Some(if self.is_image() {
            InputBlock::InputImage { file_id, filename }
        } else {
            InputBlock::InputFile { file_id, filename }
        })
    }

    /// The tile's second line: `TXT · 42 B`, or the size alone when the
    /// name has no extension (`ComposerAttachments.tsx:155-159`).
    pub fn meta(&self) -> (Option<String>, String) {
        let extension = self
            .name
            .rfind('.')
            .map(|dot| self.name[dot + 1..].to_uppercase())
            .filter(|extension| !extension.is_empty());
        (extension, format_size(self.size))
    }

    /// The Lucide icon of its file card (`iconForFile`,
    /// `ComposerAttachments.tsx:57-116`), by the name lucide-react 1.57.0
    /// gives each of the official icons.
    pub fn icon(&self) -> &'static str {
        match extension_of(&self.name).as_str() {
            "pdf" | "doc" | "docx" | "txt" | "md" | "rtf" => "file-text",
            "xls" | "xlsx" | "csv" | "tsv" => "file-spreadsheet",
            "ppt" | "pptx" | "key" => "presentation",
            "zip" | "rar" | "7z" | "tar" | "gz" => "file-archive",
            "json" | "jsonl" => "file-braces",
            "js" | "jsx" | "ts" | "tsx" | "py" | "rb" | "go" | "rs" | "java" | "html" | "css"
            | "xml" | "yaml" | "yml" | "toml" => "file-code-corner",
            "sql" | "db" | "sqlite" | "sqlite3" => "database",
            "ttf" | "otf" | "woff" | "woff2" => "file-type",
            _ if self.mime.starts_with("image/") => "file-image",
            _ if self.mime.starts_with("video/") => "file-video-camera",
            _ if self.mime.starts_with("audio/") => "file-headphone",
            _ => "file",
        }
    }
}

/// A size as the tile shows it: `42 B`, `176 KB`, `6.5 MB`
/// (`formatFileSize`, `ComposerAttachments.tsx:49-55`).
pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return t!("composer.size_b", size = bytes).to_string();
    }
    let kb = bytes as f64 / 1024.;
    if kb < 1024. {
        return t!("composer.size_kb", size = kb.round()).to_string();
    }
    t!("composer.size_mb", size = format!("{:.1}", kb / 1024.)).to_string()
}

/// The lowercase extension of `name`, without its dot: what follows its
/// last dot, so `.env` is `env`, and nothing when it has no dot, so
/// `Dockerfile` has none (`extensionOf`, `attachments.ts:192-195`).
fn extension_of(name: &str) -> String {
    name.rfind('.')
        .map(|dot| name[dot + 1..].to_lowercase())
        .unwrap_or_default()
}

/// The type a browser gives a file with this name, which the upload
/// declares (`form.append("file", file)` sends `file.type`).
pub fn mime_for(name: &str) -> &'static str {
    match extension_of(name).as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "tif" | "tiff" => "image/tiff",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "jsonl" => "application/jsonl",
        "ndjson" => "application/x-ndjson",
        "ipynb" => "application/x-ipynb+json",
        "js" | "mjs" | "cjs" => "text/javascript",
        "md" | "markdown" => "text/markdown",
        "csv" => "text/csv",
        "tsv" => "text/tab-separated-values",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "xml" => "text/xml",
        "yaml" | "yml" => "text/yaml",
        "zip" => "application/zip",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "db" | "sqlite" | "sqlite3" => "application/vnd.sqlite3",
        "mp4" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        extension if TEXT_CODE_EXTENSIONS.contains(&extension) => "text/plain",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::{Attachment, Candidate, Category, Rejection, Source, Upload, format_size};
    use crate::server::wire::InputBlock;

    fn candidate(name: &str, size: u64) -> Candidate {
        Candidate {
            name: name.to_owned(),
            mime: super::mime_for(name).to_owned(),
            size,
            source: Source::Bytes(Vec::new().into()),
        }
    }

    const MB: u64 = 1024 * 1024;

    #[test]
    fn supported_files_get_their_category() {
        assert_eq!(candidate("shot.png", 10).check(), Ok(Category::Image));
        assert_eq!(candidate("spec.pdf", 10).check(), Ok(Category::Pdf));
        assert_eq!(candidate("notes.txt", 10).check(), Ok(Category::Text));
        assert_eq!(candidate("main.rs", 10).check(), Ok(Category::Text));
        assert_eq!(candidate("data.json", 10).check(), Ok(Category::Text));
        assert_eq!(candidate("archive.zip", 10).check(), Ok(Category::File));
    }

    #[test]
    fn an_unknown_type_is_refused_by_name() {
        assert_eq!(
            candidate("blob.bin", 10).check(),
            Err(Rejection::Unsupported {
                name: "blob.bin".into()
            })
        );
        assert_eq!(
            candidate("Makefile", 10).check(),
            Err(Rejection::Unsupported {
                name: "Makefile".into()
            })
        );
    }

    #[test]
    fn a_dotfile_is_told_by_the_text_after_its_dot() {
        assert_eq!(super::mime_for(".env"), "text/plain");
        assert_eq!(candidate(".env", 10).check(), Ok(Category::Text));
        assert_eq!(candidate("app.dockerfile", 10).check(), Ok(Category::Text));
    }

    #[test]
    fn a_name_without_a_dot_has_no_extension_as_the_official_check_reads_it() {
        assert_eq!(super::mime_for("Dockerfile"), "application/octet-stream");
        assert_eq!(
            candidate("Dockerfile", 10).check(),
            Err(Rejection::Unsupported {
                name: "Dockerfile".into()
            })
        );
    }

    #[test]
    fn a_folder_or_a_missing_file_named_pdf_is_refused() {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let folder = dir.path().join("report.pdf");
        std::fs::create_dir(&folder).expect("a folder");
        for path in [folder, dir.path().join("missing.pdf")] {
            assert!(
                matches!(
                    Candidate::from_path(path.clone()).check(),
                    Err(Rejection::Unsupported { .. })
                ),
                "{}",
                path.display()
            );
        }
        let file = dir.path().join("spec.pdf");
        std::fs::write(&file, b"%PDF-1.4").expect("a file");
        assert_eq!(Candidate::from_path(file).check(), Ok(Category::Pdf));
    }

    #[test]
    fn a_pasted_image_is_named_for_its_format() {
        assert_eq!(
            Candidate::pasted_image("image/png", vec![1]).name,
            "image.png"
        );
        assert_eq!(
            Candidate::pasted_image("image/jpeg", vec![1]).name,
            "image.jpg"
        );
        assert_eq!(
            Candidate::pasted_image("image/gif", vec![1]).name,
            "image.gif"
        );
        assert_eq!(
            Candidate::pasted_image("image/webp", vec![1]).name,
            "image.webp"
        );
        let jpeg = Attachment::new(0, Candidate::pasted_image("image/jpeg", vec![1]));
        assert_eq!(jpeg.meta().0.as_deref(), Some("JPG"));
    }

    #[test]
    fn an_unnamed_file_is_called_file() {
        let mut unnamed = candidate("", 10);
        unnamed.mime = String::new();
        assert_eq!(
            unnamed.check(),
            Err(Rejection::Unsupported {
                name: "file".into()
            })
        );
    }

    #[test]
    fn each_type_has_its_own_cap() {
        assert!(candidate("notes.txt", 10 * MB).check().is_ok());
        assert_eq!(
            candidate("big.txt", 10 * MB + 1).check(),
            Err(Rejection::TooLarge {
                name: "big.txt".into(),
                category: Category::Text,
                limit_mb: 10
            })
        );
        assert!(candidate("photo.png", 50 * MB).check().is_ok());
        assert!(candidate("photo.png", 50 * MB + 1).check().is_err());
        assert_eq!(
            candidate("logo.svg", 5 * MB + 1).check(),
            Err(Rejection::TooLarge {
                name: "logo.svg".into(),
                category: Category::Image,
                limit_mb: 5
            })
        );
        assert!(candidate("spec.pdf", 20 * MB + 1).check().is_err());
    }

    #[test]
    fn sizes_read_as_the_official_tile_shows_them() {
        assert_eq!(format_size(42), "42 B");
        assert_eq!(format_size(180_224), "176 KB");
        assert_eq!(format_size(6_815_744), "6.5 MB");
    }

    #[test]
    fn an_uploaded_image_is_an_input_image_and_a_file_an_input_file() {
        let mut image = Attachment::new(0, candidate("shot.png", 157));
        assert_eq!(image.block(), None);
        image.upload = Upload::Uploaded {
            file_id: "f1".into(),
            filename: "shot.jpg".into(),
        };
        assert_eq!(
            image.block(),
            Some(InputBlock::InputImage {
                file_id: "f1".into(),
                filename: "shot.jpg".into()
            })
        );
        let mut notes = Attachment::new(1, candidate("notes.txt", 42));
        notes.upload = Upload::Uploaded {
            file_id: "f2".into(),
            filename: "notes.txt".into(),
        };
        assert!(matches!(notes.block(), Some(InputBlock::InputFile { .. })));
        assert_eq!(notes.meta(), (Some("TXT".into()), "42 B".into()));
        assert_eq!(notes.icon(), "file-text");
    }
}

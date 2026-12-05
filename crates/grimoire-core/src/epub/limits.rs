//! Resource limits and typed errors for hostile EPUB package reading.

use std::fmt;

/// Maximum EPUB archive bytes accepted from a stream (128 MiB).
pub const MAX_ARCHIVE_BYTES: u64 = 128 * 1024 * 1024;

/// Maximum number of entries in the ZIP central directory.
pub const MAX_ZIP_ENTRIES: usize = 8_192;

/// Maximum ZIP central directory size in bytes (4 MiB), checked before index allocation.
pub const MAX_CENTRAL_DIR_BYTES: u64 = 4 * 1024 * 1024;

/// Maximum UTF-8 byte length for any normalized archive entry path.
pub const MAX_PATH_BYTES: usize = 512;

/// Maximum decompressed bytes for each package XML document (container, OPF, nav, NCX,
/// encryption, rights) (512 KiB).
pub const MAX_PACKAGE_FILE_BYTES: usize = 512 * 1024;

/// Maximum number of spine items in an OPF package.
pub const MAX_SPINE_ITEMS: usize = 2_048;

/// Maximum sum of declared uncompressed entry sizes across the archive (512 MiB).
pub const MAX_UNCOMPRESSED_ARCHIVE_BYTES: u64 = 512 * 1024 * 1024;

/// Maximum XML element nesting depth.
pub const MAX_XML_DEPTH: usize = 64;

/// Maximum XML attributes on a single element.
pub const MAX_XML_ATTRIBUTES: usize = 64;

/// Maximum XML pull-parser events per document.
pub const MAX_XML_EVENTS: usize = 100_000;

/// Maximum navigation or page-list links collected from nav/NCX.
pub const MAX_LINKS_AND_IDS: usize = 8_192;

/// Specific resource limit exceeded while opening or parsing an EPUB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LimitKind {
    ArchiveBytes,
    ZipEntries,
    CentralDirectoryBytes,
    PathBytes,
    PackageFileBytes,
    SpineItems,
    UncompressedArchiveBytes,
    XmlDepth,
    XmlAttributes,
    XmlEvents,
    LinksAndIds,
}

impl fmt::Display for LimitKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::ArchiveBytes => "archive size exceeds 128 MiB",
            Self::ZipEntries => "archive has more than 8,192 entries",
            Self::CentralDirectoryBytes => "ZIP central directory exceeds 4 MiB",
            Self::PathBytes => "archive path exceeds 512 UTF-8 bytes",
            Self::PackageFileBytes => "package document exceeds 512 KiB",
            Self::SpineItems => "spine has more than 2,048 items",
            Self::UncompressedArchiveBytes => "uncompressed archive total exceeds 512 MiB",
            Self::XmlDepth => "XML nesting exceeds 64 levels",
            Self::XmlAttributes => "XML element has more than 64 attributes",
            Self::XmlEvents => "XML document exceeds 100,000 events",
            Self::LinksAndIds => "navigation links exceed 8,192 entries",
        };
        f.write_str(label)
    }
}

/// Typed errors returned when opening or reading an EPUB package.
///
/// The app maps each variant to the owner-facing messages in the rc36 reader design.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EpubError {
    /// Content is protected by DRM or unknown encryption.
    DrmProtected(String),
    /// The input is not an EPUB (missing ZIP structure or missing/wrong `mimetype`).
    NotAnEpub(String),
    /// The archive or package XML is malformed, unsafe, or uses unsupported ZIP features.
    Damaged(String),
    /// A specific resource limit from the design table was exceeded.
    LimitExceeded(LimitKind),
}

impl fmt::Display for EpubError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DrmProtected(_) => {
                f.write_str("This book is protected by DRM. WrOS can open a DRM-free EPUB.")
            }
            Self::NotAnEpub(reason) => write!(f, "Not an EPUB: {reason}"),
            Self::Damaged(reason) => write!(f, "Damaged EPUB: {reason}"),
            Self::LimitExceeded(limit) => write!(f, "EPUB exceeds safety limit: {limit}"),
        }
    }
}

impl std::error::Error for EpubError {}

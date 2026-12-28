mod download;
mod upload;

pub use download::{DownloadArgs, execute_download};
pub use upload::{
    HostSelector, UploadArgs, UploadCommand, UploadOptions, execute_upload, parse_upload_args,
    split_targets, validate_upload_flags,
};

#[cfg(test)]
mod tests;

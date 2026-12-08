use anyhow::{Context, Result};
use pdfium_render::prelude::*;
use std::sync::OnceLock;

/// Process-wide PDFium handle (safe across threads via `thread_safe` crate feature).
static PDFIUM: OnceLock<Pdfium> = OnceLock::new();

pub fn get_pdfium() -> Result<&'static Pdfium> {
    if let Some(instance) = PDFIUM.get() {
        return Ok(instance);
    }

    let bindings = bind_platform_pdfium()
        .context("Failed to dynamically load PDFium library on current platform")?;
    let instance = Pdfium::new(bindings);

    let _ = PDFIUM.set(instance);
    Ok(PDFIUM.get().expect("PDFIUM initialized"))
}

fn bind_platform_pdfium() -> Result<Box<dyn PdfiumLibraryBindings>, PdfiumError> {
    #[cfg(target_os = "android")]
    {
        Pdfium::bind_to_library("libpdfium.so")
    }

    #[cfg(target_os = "ios")]
    {
        Pdfium::bind_to_library("@rpath/pdfium.framework/pdfium")
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        Pdfium::bind_to_library(Pdfium::pdfium_platform_library_name_at_path("./target/pdfium"))
            .or_else(|_| Pdfium::bind_to_system_library())
    }
}

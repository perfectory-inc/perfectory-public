//! A paper as pictures of its pages.
//!
//! What a member uploads is a picture or a PDF anyone may have made, so it is opened in a process of its own
//! (`foundation-member-api open-paper`): it has no setting or secret of the service, at most [`MEMORY`] and [`CPU_SECONDS`],
//! and its end, whatever it was, is only a paper that does not open. Each page comes out as a JPEG of its pixels alone:
//! no metadata, and no text beside the picture a covered number could be read from.

use std::{
    io::{Cursor, Read, Write},
    path::PathBuf,
    process::Stdio,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};

use anyhow::{ensure, Context as _};
use hayro::{
    hayro_interpret::{
        font::{FontData, FontQuery},
        hayro_syntax::Pdf,
        InterpreterSettings,
    },
    vello_cpu::color::palette::css::WHITE,
    PixmapSettings, RenderCache, RenderSettings,
};
use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, RgbImage};
use tokio::{io::AsyncWriteExt as _, process::Command, sync::Semaphore};

/// The longer side a page is kept at, at most: an A4 page at about 200 dots an inch.
const LONG_SIDE: u32 = 2400;
/// The longer side and the bytes of a picture the reader takes, at most (`DetectDocumentText`'s quotas).
const READ_SIDE: u32 = 10_000;
const READ_BYTES: usize = 10_000_000;
/// The most pixels a picture may declare.
const MOST_PIXELS: u64 = 50_000_000;
/// The JPEG quality a page is kept at, and the one it is read at as it was sent.
const QUALITY: u8 = 85;
const READ_QUALITY: u8 = 95;
/// The most the opening process may hold.
#[cfg(target_os = "linux")]
const MEMORY: u64 = 352 << 20;
/// The most it may compute.
#[cfg(target_os = "linux")]
const CPU_SECONDS: u64 = 90;
/// What a PDF that names a Korean font without carrying it is drawn with (the image's `fonts-nanum`): the default draws
/// none of its letters.
const KOREAN_FONT: &str = "/usr/share/fonts/truetype/nanum/NanumGothic.ttf";

/// A paper opened.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Opened {
    /// How many pages it has.
    pub count: usize,
    /// Its pages; none when it has more than were asked for.
    pub pages: Vec<Page>,
}

/// A page as pictures, each a JPEG.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Page {
    /// As it is kept.
    pub kept: Vec<u8>,
    /// As large as it was sent, when that is larger: a reader reads a photo best before it is made smaller.
    pub as_sent: Option<Vec<u8>>,
}

impl From<Vec<u8>> for Page {
    fn from(kept: Vec<u8>) -> Self {
        Self {
            kept,
            as_sent: None,
        }
    }
}

/// Opens papers, one at a time: a task has the memory for one.
pub struct Opener {
    program: PathBuf,
    turn: Semaphore,
}

impl Opener {
    /// The opener that runs `program` (this service's own).
    #[must_use]
    pub const fn new(program: PathBuf) -> Self {
        Self {
            program,
            turn: Semaphore::const_new(1),
        }
    }

    /// The opener of the program running now.
    ///
    /// # Errors
    /// The program does not know where it is.
    pub fn own() -> anyhow::Result<Self> {
        Ok(Self::new(
            std::env::current_exe().context("the service's own program")?,
        ))
    }

    /// `paper` opened, with its pages when it has at most `most`; `None` when it does not open `within` that time.
    ///
    /// # Errors
    /// The process does not start.
    pub async fn open(
        &self,
        paper: &[u8],
        most: usize,
        within: Duration,
    ) -> anyhow::Result<Option<Opened>> {
        let _turn = self.turn.acquire().await?;
        let mut process = Command::new(&self.program)
            .args(["open-paper", "--most", &most.to_string()])
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .context("the process that opens a paper does not start")?;
        let mut stdin = process.stdin.take().context("the process takes no paper")?;
        let ended = tokio::time::timeout(within, async {
            // It reads the whole paper before it answers; one that ended early takes no more, which its end tells.
            let _ = stdin.write_all(paper).await;
            drop(stdin);
            process.wait_with_output().await
        })
        .await;
        let Ok(output) = ended else {
            tracing::warn!("a paper did not open in time");
            return Ok(None);
        };
        let output = output.context("the process that opens a paper")?;
        if !output.status.success() {
            tracing::warn!(status = %output.status, "a paper did not open");
            return Ok(None);
        }
        Ok(framed(&output.stdout))
    }
}

/// What the process wrote: the count of pages, then each page's two pictures, each after its length (0: none).
fn framed(mut written: &[u8]) -> Option<Opened> {
    let number = |from: &mut &[u8]| {
        let (four, rest) = from.split_first_chunk::<4>()?;
        *from = rest;
        usize::try_from(u32::from_le_bytes(*four)).ok()
    };
    let count = number(&mut written)?;
    let mut pages = Vec::new();
    let picture = |from: &mut &[u8]| {
        let length = number(from)?;
        let (picture, rest) = from.split_at_checked(length)?;
        *from = rest;
        Some(picture.to_vec())
    };
    while !written.is_empty() {
        pages.push(Page {
            kept: picture(&mut written)?,
            as_sent: picture(&mut written).map(|large| (!large.is_empty()).then_some(large))?,
        });
    }
    Some(Opened { count, pages })
}

/// The process's settings.
#[derive(Debug, clap::Args)]
pub struct OpenSettings {
    /// How many pages the paper may have for its pages to be written; with 0 it is only looked at.
    #[arg(long)]
    pub most: usize,
}

/// Runs `open-paper`: the paper from the standard input, its count of pages and its pages to the standard output.
///
/// # Errors
/// The paper does not open.
pub fn run(settings: &OpenSettings) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use rustix::process::{setrlimit, Resource, Rlimit};
        let at_most = |most| Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        setrlimit(Resource::Data, at_most(MEMORY))?;
        setrlimit(Resource::Cpu, at_most(CPU_SECONDS))?;
    }
    let mut paper = Vec::new();
    std::io::stdin().lock().read_to_end(&mut paper)?;
    let mut out = std::io::stdout().lock();
    if !paper.starts_with(b"%PDF-") {
        let page = picture(&paper)?;
        number(&mut out, 1)?;
        if settings.most > 0 {
            write(&mut out, &page)?;
        }
        return Ok(out.flush()?);
    }
    let pdf = Pdf::new(paper).map_err(|error| anyhow::anyhow!("not a PDF: {error:?}"))?;
    let count = pdf.pages().len();
    ensure!(count > 0, "a PDF of no page");
    number(&mut out, count)?;
    if count <= settings.most {
        let cache = RenderCache::new();
        // What it cannot draw (a font, a picture) would be missing from the only copy kept.
        let missing = Arc::new(AtomicBool::new(false));
        let warned = missing.clone();
        let interpreter = InterpreterSettings {
            font_resolver: Arc::new(font),
            warning_sink: Arc::new(move |_| warned.store(true, Ordering::Relaxed)),
            ..InterpreterSettings::default()
        };
        for page in pdf.pages().iter() {
            let (width, height) = page.render_dimensions();
            let long = width.max(height);
            ensure!(long.is_finite() && long > 0.0, "a page of no size");
            #[allow(clippy::cast_precision_loss, reason = "a few thousand pixels")]
            let scale = LONG_SIDE as f32 / long;
            let drawn = hayro::render(
                page,
                &cache,
                &interpreter,
                &RenderSettings::default(),
                &PixmapSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                },
            );
            ensure!(
                !missing.load(Ordering::Relaxed),
                "a page has what it cannot draw"
            );
            let pixels = drawn
                .data()
                .iter()
                .flat_map(|pixel| [pixel.r, pixel.g, pixel.b])
                .collect();
            let page = RgbImage::from_raw(drawn.width().into(), drawn.height().into(), pixels)
                .context("a page's pixels are not its size")?;
            write(&mut out, &jpeg(&page)?.into())?;
        }
    }
    Ok(out.flush()?)
}

fn number(out: &mut impl Write, of: usize) -> anyhow::Result<()> {
    Ok(out.write_all(&u32::try_from(of)?.to_le_bytes())?)
}

fn write(out: &mut impl Write, page: &Page) -> anyhow::Result<()> {
    for picture in [&page.kept[..], page.as_sent.as_deref().unwrap_or_default()] {
        number(out, picture.len())?;
        out.write_all(picture)?;
    }
    Ok(())
}

/// The font a PDF names and does not carry.
fn font(asked: &FontQuery) -> Option<(FontData, u32)> {
    match asked {
        FontQuery::Standard(font) => Some(font.get_font_data()),
        // Only a font of an East Asian writing has a character collection.
        FontQuery::Fallback(font) => std::fs::read(KOREAN_FONT)
            .ok()
            .filter(|_| font.character_collection.is_some())
            .map(|korean| -> (FontData, u32) { (Arc::new(korean), 0) })
            .or_else(|| Some(font.pick_standard_font().get_font_data())),
    }
}

/// `paper`, a picture, turned upright: no larger than a page is kept, and as it was sent when that is larger.
fn picture(paper: &[u8]) -> anyhow::Result<Page> {
    let page = foundation_media_originals::upright(paper, MOST_PIXELS)?;
    let long = page.width().max(page.height());
    if long <= LONG_SIDE {
        return Ok(jpeg(&page.into_rgb8())?.into());
    }
    let as_sent = match &page {
        // A camera's photo. Another kind of picture has no room here for a second copy of its pixels.
        DynamicImage::ImageRgb8(pixels) if long <= READ_SIDE => {
            Some(encoded(pixels, READ_QUALITY)?).filter(|picture| picture.len() <= READ_BYTES)
        }
        _ => None,
    };
    let page = page.resize(LONG_SIDE, LONG_SIDE, FilterType::Triangle);
    Ok(Page {
        kept: jpeg(&page.into_rgb8())?,
        as_sent,
    })
}

/// `page` as it is kept.
///
/// # Errors
/// The encoder refuses it.
pub fn jpeg(page: &RgbImage) -> anyhow::Result<Vec<u8>> {
    encoded(page, QUALITY)
}

fn encoded(page: &RgbImage, quality: u8) -> anyhow::Result<Vec<u8>> {
    let mut picture = Vec::new();
    page.write_with_encoder(JpegEncoder::new_with_quality(
        Cursor::new(&mut picture),
        quality,
    ))
    .context("a page was not written")?;
    Ok(picture)
}

/// The pixels of a page we wrote.
///
/// # Errors
/// It is not one.
pub fn pixels(page: &[u8]) -> anyhow::Result<RgbImage> {
    image::load_from_memory(page)
        .map(DynamicImage::into_rgb8)
        .context("a page does not open")
}

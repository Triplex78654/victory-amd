//! What the card says shaders read by index (`VICTORY_EVICT_UNREAD`, on by
//! default): a shader that picks a texture from the title's view heap itself,
//! at an index it computes, stores the frame at that slot in a buffer of the
//! card's (`victory_shader::emit::READ_MARKS_SLOTS`). The host writes the
//! frame there at each present and reads the marks back every [`EVERY`]
//! presents. A texture held by such slots alone (they keep what they view, and
//! one the title never rewrites kept its texture until its memory was
//! unmapped: while driving the copies grew to 5.8 GB, the card over its
//! budget) can then go while the card is over its keep line, once no shader
//! read those slots for [`frames`] frames; a slot read again after that is
//! made again (`crate::descriptor::host::HostHeap::read_again`). Draws tell
//! the host the slots their tables read (`HostHeap::tabled`): those are not
//! marked. Before this, unread was guessed on the CPU and 89% of the copies
//! let go were made again at once.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use victory_shader::emit::{READ_MARKS_BYTES, READ_MARKS_EPOCH, READ_MARKS_SLOTS};
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;

/// Presents between read-backs of the marks.
const EVERY: u64 = 4;

/// Whether shaders mark the textures they pick by index and textures held by
/// slots no shader read go over the keep line (`VICTORY_EVICT_UNREAD=0`:
/// neither; such textures stay, and translations are the ones before).
pub(crate) fn on() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("VICTORY_EVICT_UNREAD").is_none_or(|v| v != "0"))
}

/// Frames (as `crate::frame::current` counts them) a slot goes unread before
/// what it holds may go (`VICTORY_EVICT_UNREAD_FRAMES`, 300).
pub(crate) fn frames() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    *N.get_or_init(|| {
        std::env::var("VICTORY_EVICT_UNREAD_FRAMES").ok().and_then(|v| v.trim().parse().ok()).unwrap_or(300)
    })
}

struct Marks {
    /// The card's: shaders store into it (common between lists).
    card: ID3D12Resource,
    /// Where it is read back to, mapped.
    back: ID3D12Resource,
    data: *const u32,
}

// SAFETY: the mapping lives as long as the process; reads of it race the
// card's copies by design (a dword is old or new).
unsafe impl Send for Marks {}
// SAFETY: as above.
unsafe impl Sync for Marks {}

static MARKS: OnceLock<Option<Marks>> = OnceLock::new();

/// The highest title slot count of a view heap: how many marks are read back.
static SLOTS: AtomicU32 = AtomicU32::new(0);
/// The frame of the first read-back recorded (0: none yet), and of the last.
static FIRST: AtomicU64 = AtomicU64::new(0);
static LAST: AtomicU64 = AtomicU64::new(0);
static PRESENTS: AtomicU64 = AtomicU64::new(0);

fn make() -> Option<Marks> {
    let host = crate::host::host()?;
    let card = host.uav_buffer(u64::from(READ_MARKS_BYTES))?;
    crate::host::name(&card, || "texture read marks".into());
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Width: u64::from(READ_MARKS_SLOTS) * 4,
        Height: 1,
        DepthOrArraySize: 1,
        MipLevels: 1,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ..Default::default()
    };
    let mut back: Option<ID3D12Resource> = None;
    let mut data = std::ptr::null_mut();
    // SAFETY: plain creation and a lasting mapping of a read-back buffer
    // (zeroed: no slot read yet).
    let made = unsafe {
        host.device
            .CreateCommittedResource(
                &D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_READBACK, ..Default::default() },
                D3D12_HEAP_FLAG_NONE,
                &desc,
                D3D12_RESOURCE_STATE_COPY_DEST,
                None,
                &mut back,
            )
            .and_then(|()| back.as_ref().ok_or_else(windows::core::Error::empty)?.Map(0, None, Some(&mut data)))
    };
    if let Err(e) = made {
        tracing::warn!(error = %e, "no read-back of the texture read marks: textures only slots hold stay");
        return None;
    }
    tracing::info!(
        "texture read marks (VICTORY_EVICT_UNREAD): shaders that pick textures from the view heap mark them; read back every {EVERY} presents; textures only unread slots hold go over the keep line after {} frames",
        frames()
    );
    Some(Marks { card, back: back?, data: data.cast() })
}

/// The marks' view at `at`, the last slot of a view heap whose title slots
/// number `count` (`victory_shader::emit::read_marks_slot`).
pub(crate) fn put_view(at: D3D12_CPU_DESCRIPTOR_HANDLE, count: u32) {
    let Some(host) = crate::host::host() else { return };
    let Some(marks) = MARKS.get_or_init(make) else { return };
    SLOTS.fetch_max(count.min(READ_MARKS_SLOTS), Relaxed);
    let desc = D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: DXGI_FORMAT_R32_TYPELESS,
        ViewDimension: D3D12_UAV_DIMENSION_BUFFER,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Buffer: D3D12_BUFFER_UAV {
                NumElements: READ_MARKS_EPOCH + 1,
                Flags: D3D12_BUFFER_UAV_FLAG_RAW,
                ..Default::default()
            },
        },
    };
    // SAFETY: a slot of a heap of ours; a live buffer.
    unsafe { host.device.CreateUnorderedAccessView(&marks.card, None, Some(&desc), at) };
}

/// At a present, in its list `list`: the frame for the marks of the lists
/// after it, and every [`EVERY`]th present the marks read back first.
pub(crate) fn record(list: &ID3D12GraphicsCommandList) {
    let Some(Some(marks)) = MARKS.get() else { return };
    let Ok(list2) = list.cast::<ID3D12GraphicsCommandList2>() else { return };
    let frame = crate::frame::current();
    let back = PRESENTS.fetch_add(1, Relaxed).is_multiple_of(EVERY);
    let slots = SLOTS.load(Relaxed);
    use crate::host::transition;
    // SAFETY: an open list; both buffers live as long as the process. The
    // marks are common between lists (shaders use them through the heap,
    // which promotes and decays them).
    unsafe {
        let mut state = D3D12_RESOURCE_STATE_COMMON;
        if back && slots > 0 {
            list.ResourceBarrier(&[transition(&marks.card, state, D3D12_RESOURCE_STATE_COPY_SOURCE)]);
            list.CopyBufferRegion(&marks.back, 0, &marks.card, 0, u64::from(slots) * 4);
            state = D3D12_RESOURCE_STATE_COPY_SOURCE;
            if FIRST.load(Relaxed) == 0 {
                FIRST.store(frame.max(1), Relaxed);
            }
            LAST.store(frame, Relaxed);
        }
        list.ResourceBarrier(&[transition(&marks.card, state, D3D12_RESOURCE_STATE_COPY_DEST)]);
        let epoch = D3D12_WRITEBUFFERIMMEDIATE_PARAMETER {
            Dest: marks.card.GetGPUVirtualAddress() + u64::from(READ_MARKS_EPOCH) * 4,
            Value: frame as u32,
        };
        list2.WriteBufferImmediate(1, &epoch, None);
        list.ResourceBarrier(&[transition(&marks.card, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON)]);
    }
}

/// The mark of title slot `slot` as last read back (frame plus one, 0:
/// never), or `None` when nothing is known of it: no marks, a slot past those
/// read back, or fewer than [`frames`] frames of them.
fn mark(slot: u32, frame: u64) -> Option<u32> {
    let Some(Some(marks)) = MARKS.get() else { return None };
    let first = FIRST.load(Relaxed);
    if first == 0 || frame < first + frames() || slot >= SLOTS.load(Relaxed) {
        return None;
    }
    // SAFETY: inside the mapping; the card may be copying into it: the
    // dword is the one before or after.
    Some(unsafe { marks.data.add(slot as usize).read_volatile() })
}

/// Whether mark `mark` says a read within the `frames` frames before `frame`
/// (a mark ahead of `frame` too: the frame went on meanwhile).
fn read_lately(mark: u32, frame: u64, frames: u64) -> bool {
    if mark == 0 {
        return false;
    }
    let ago = (frame as u32).wrapping_sub(mark - 1) as i32;
    ago < 0 || ago as u64 <= frames
}

/// Whether shaders may have picked title slot `slot` by index within the last
/// [`frames`] frames before `frame`: yes, unless the marks say no.
pub(crate) fn read_within(slot: u32, frame: u64) -> bool {
    mark(slot, frame).is_none_or(|m| read_lately(m, frame, frames()))
}

/// Whether a slot let go in `frame`, when the marks said it was not read
/// ([`read_within`]), was read since: its marks say so now.
pub(crate) fn read_since(slot: u32, frame: u64) -> bool {
    let Some(Some(marks)) = MARKS.get() else { return false };
    if slot >= SLOTS.load(Relaxed) {
        return false;
    }
    // SAFETY: as in `mark`.
    let m = unsafe { marks.data.add(slot as usize).read_volatile() };
    read_lately(m, frame, frames())
}

/// The frame of the last read-back recorded: the marks have news when this
/// moves (0: none yet).
pub(crate) fn last() -> u64 {
    LAST.load(Relaxed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mark is the frame plus one: read within the window, or not, or
    /// never; a mark from ahead of the frame counts as a read.
    #[test]
    fn marks_tell_reads_within_the_window() {
        let at = |frame: u64| frame as u32 + 1;
        assert!(!read_lately(0, 1000, 300));
        assert!(read_lately(at(1000), 1000, 300));
        assert!(read_lately(at(700), 1000, 300));
        assert!(!read_lately(at(699), 1000, 300));
        assert!(read_lately(at(1003), 1000, 300));
        // Across the wrap of the 32-bit frame.
        assert!(read_lately(at(u64::from(u32::MAX) - 5), u64::from(u32::MAX) + 10, 300));
    }
}

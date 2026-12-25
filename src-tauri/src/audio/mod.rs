//! Listens to the sound the PC is playing and reports its beats. Nothing is recorded or changed.

mod beat;

use std::{
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use windows::{
    Win32::{
        Foundation::{WAIT_EVENT, WAIT_FAILED, WAIT_OBJECT_0},
        Media::{Audio::*, Multimedia::WAVE_FORMAT_IEEE_FLOAT},
        System::{
            Com::{
                CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
                CoUninitialize,
            },
            Threading::{WaitForMultipleObjects, WaitForSingleObject},
        },
    },
    core::{Error, Result},
};

use crate::event::Event;
use beat::Detector;

const RETRY_DELAY_MS: u32 = 2000;
/// How often to check whether the user switched to other speakers or headphones.
const DEVICE_CHECK_INTERVAL: Duration = Duration::from_secs(1);
/// 200 ms of room, in units of 100 ns, so a busy PC doesn't lose sound.
const BUFFER_DURATION: i64 = 2_000_000;
const BYTES_PER_SAMPLE: u32 = 4;

/// Listens until dropped.
pub struct Listener {
    /// Strongest beat since last asked, as the bits of an f32 from 0 to 1.
    strongest: Arc<AtomicU32>,
    stop: Arc<Event>,
}

impl Listener {
    pub fn start() -> Result<Self> {
        let listener = Self {
            strongest: Arc::default(),
            stop: Arc::new(Event::latching()?),
        };
        let (strongest, stop) = (listener.strongest.clone(), listener.stop.clone());
        thread::spawn(move || listen(&strongest, &stop));
        Ok(listener)
    }

    /// The strongest beat since the last call, from 0 (none) to 1.
    pub fn take_beat(&self) -> f32 {
        f32::from_bits(self.strongest.swap(0, Ordering::Relaxed))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // The thread stops on its own; waiting for it would hold up drawing.
        self.stop.set();
    }
}

fn listen(strongest: &AtomicU32, stop: &Event) {
    // Balanced by CoUninitialize; this thread is new, so it can't already be in another mode.
    if let Err(e) = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok() {
        eprintln!("beat sync is off: {e}");
        return;
    }
    loop {
        let result = capture(strongest, stop);
        if let Err(e) = &result {
            eprintln!("can't hear the PC's sound, retrying: {e}");
        }
        let delay = if result.is_err() { RETRY_DELAY_MS } else { 0 };
        if unsafe { WaitForSingleObject(stop.handle(), delay) } == WAIT_OBJECT_0 {
            break;
        }
    }
    unsafe { CoUninitialize() };
}

/// Returns when told to stop, or when the default output device changes.
fn capture(strongest: &AtomicU32, stop: &Event) -> Result<()> {
    let ready = Event::new()?;
    // Windows converts whatever the device plays to this: one channel, just enough for bass.
    let format = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
        nChannels: 1,
        nSamplesPerSec: beat::SAMPLE_RATE,
        nAvgBytesPerSec: beat::SAMPLE_RATE * BYTES_PER_SAMPLE,
        nBlockAlign: BYTES_PER_SAMPLE as u16,
        wBitsPerSample: BYTES_PER_SAMPLE as u16 * 8,
        cbSize: 0,
    };
    unsafe {
        let devices: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        let device_id = id_of(&device)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        client.Initialize(
            AUDCLNT_SHAREMODE_SHARED,
            AUDCLNT_STREAMFLAGS_LOOPBACK
                | AUDCLNT_STREAMFLAGS_EVENTCALLBACK
                | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
                | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            BUFFER_DURATION,
            0,
            &format,
            None,
        )?;
        client.SetEventHandle(ready.handle())?;
        let sound: IAudioCaptureClient = client.GetService()?;
        client.Start()?;

        let mut detector = Detector::new();
        let mut last_check = Instant::now();
        loop {
            // Windows sends nothing while the PC is silent, so the wait also has a time limit.
            let limit = DEVICE_CHECK_INTERVAL.as_millis() as u32;
            match WaitForMultipleObjects(&[stop.handle(), ready.handle()], false, limit) {
                WAIT_OBJECT_0 => return Ok(()),
                WAIT_FAILED => return Err(Error::from_thread()),
                WAIT_EVENT(_) => {}
            }
            let beat = read_all(&sound, &mut detector)?;
            // For positive numbers, a larger f32 also has larger bits.
            strongest.fetch_max(beat.to_bits(), Ordering::Relaxed);
            if last_check.elapsed() >= DEVICE_CHECK_INTERVAL {
                last_check = Instant::now();
                if id_of(&devices.GetDefaultAudioEndpoint(eRender, eMultimedia)?)? != device_id {
                    return Ok(());
                }
            }
        }
    }
}

/// Feeds all waiting sound to the detector and returns the strongest beat in it.
fn read_all(sound: &IAudioCaptureClient, detector: &mut Detector) -> Result<f32> {
    let mut strongest = 0.0_f32;
    unsafe {
        while sound.GetNextPacketSize()? > 0 {
            let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0, 0);
            sound.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
            let beat = if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                detector.push(&vec![0.0; frames as usize])
            } else if frames > 0 {
                // SAFETY: Windows filled `frames` mono f32 samples, valid until ReleaseBuffer.
                detector.push(std::slice::from_raw_parts(
                    data.cast::<f32>(),
                    frames as usize,
                ))
            } else {
                0.0
            };
            strongest = strongest.max(beat);
            sound.ReleaseBuffer(frames)?;
        }
    }
    Ok(strongest)
}

fn id_of(device: &IMMDevice) -> Result<String> {
    unsafe {
        let id = device.GetId()?;
        let text = String::from_utf16_lossy(id.as_wide());
        CoTaskMemFree(Some(id.0 as _));
        Ok(text)
    }
}

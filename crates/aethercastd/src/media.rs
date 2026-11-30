//! The media pipeline: screen capture, video encoding, MPEG-TS muxing, and
//! RTP transport.
//!
//! The constraints come from the Wi-Fi Display specification and are recorded
//! in [`docs/research/03-media-pipeline.md`]:
//!
//! * H.264 **Constrained Baseline**, no B-slices, no CABAC, one slice per
//!   picture, a 1 second GOP, and a conservative bitrate.
//! * MPEG-TS with the WFD PID map: PMT `0x0100`, PCR `0x1000`, video
//!   `0x1011`, audio `0x1100`. `mpegtsmux` exposes request pads named after
//!   the decimal PID, so the video pad is `sink_4113` and the audio pad is
//!   `sink_4352`; it exposes no dedicated PAT/PMT/PCR PID *properties*,
//!   but its `prog-map` structure does set them: `PMT_1` is the PMT PID
//!   and `PCR_1` the PCR PID for program 1 (the program number `tsmux`
//!   assigns to the default program — `PMT_0`/`PCR_0` are silently
//!   ignored). Setting both makes the muxer emit standalone PCR packets
//!   on `0x1000` instead of carrying the PCR on the first video PID.
//!   Verified byte-for-byte against GStreamer 1.24.2 on this machine; see
//!   the journal entry for issue #13, including the quirks it leaves:
//!   the standalone PCR packets all carry continuity counter 0, and the
//!   first one is emitted on PID 0x0000.
//! * `alignment=7`, so at most seven 188 byte TS packets per datagram, and
//!   `rtpmp2tpay` with payload type 33 and an MTU of 1400 — seven packets
//!   plus RTP, UDP and IPv4 headers come to 1356 bytes.
//!
//! The queue between capture and encode is **leaky**: when the encoder
//! cannot keep up, frames are dropped instead of accumulating latency. A
//! non-leaky queue is one of the defects found in GNOME Network Displays.

use gstreamer as gst;
use gstreamer::glib;
use gstreamer::gobject::GObjectExtManualGst;
use gstreamer::prelude::*;

/// Errors from building or running the pipeline.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("gstreamer error: {0}")]
    Gst(#[from] gst::glib::Error),
    #[error("gstreamer flow error: {0}")]
    Flow(#[from] gst::FlowError),
    #[error("gstreamer element error: {0}")]
    Bool(#[from] gst::glib::BoolError),
    #[error("gstreamer pad link error: {0}")]
    PadLink(#[from] gst::PadLinkError),
    #[error("{0}")]
    Other(String),
}

/// Result type for the media layer.
pub type Result<T> = std::result::Result<T, Error>;

/// Program map table PID, as the specification requires it.
pub const PID_PMT: i32 = 0x0100;
/// Program clock reference PID, as the specification requires it.
pub const PID_PCR: i32 = 0x1000;
/// Video PID.
pub const PID_VIDEO: i32 = 0x1011;
/// Audio PID.
pub const PID_AUDIO: i32 = 0x1100;

/// Request pad names `mpegtsmux` uses for the WFD PIDs.
pub const VIDEO_PAD: &str = "sink_4113";
pub const AUDIO_PAD: &str = "sink_4352";

/// The program number `tsmux` assigns to the single program in the
/// stream. The `prog-map` keys are `PMT_<program>` and `PCR_<program>`,
/// so for the default program they are `PMT_1` and `PCR_1`.
pub const PROGRAM_NUMBER: u32 = 1;

/// The `prog-map` structure that pins the muxer to the WFD PID map.
///
/// `mpegtsmux` has no PAT/PMT/PCR PID properties, but its `prog-map`
/// property — a `GstStructure` — is read when each sink pad's stream is
/// created (`gst_base_ts_mux_create_pad_stream` in GStreamer 1.24.2,
/// `subprojects/gst-plugins-bad/gst/mpegtsmux/gstbasetsmux.c`):
/// `PMT_<program>` (an unsigned int) sets the PMT PID and `PCR_<program>`
/// (an int) sets the PCR PID, after which `tsmux` emits standalone
/// PCR-only packets on that PID (`tsmux_write_stream_packet` in
/// `tsmux/tsmux.c`) and writes it into the PMT. The field types matter:
/// the PMT PID is read with `gst_structure_get_uint` and the PCR PID
/// with `G_TYPE_INT`, so a mistyped field is silently ignored — as is a
/// key for the wrong program number.
pub fn wfd_prog_map() -> gst::Structure {
    // The keys carry the program number: PMT_1 / PCR_1 for program 1.
    gst::Structure::builder("application/x-gst-tsmux-program-map")
        .field(format!("PMT_{PROGRAM_NUMBER}"), PID_PMT as u32)
        .field(format!("PCR_{PROGRAM_NUMBER}"), PID_PCR)
        .build()
}

/// RTP payload type for MPEG-TS.
pub const RTP_PAYLOAD_TYPE: i32 = 33;
/// RTP MTU: seven TS packets plus headers.
pub const RTP_MTU: u32 = 1400;

// The profile is part of the API, so that the client and the daemon agree
// on what a cast looks like.
pub use aethercast_api::{Encoder, Profile};

/// Preference order: hardware first, then the software encoder that was
/// measured at 2.64x realtime for 720p30.
const ENCODER_PREFERENCE: &[Encoder] = &[Encoder::Vaapi, Encoder::X264, Encoder::OpenH264];

/// Where the pipeline sends its media.
#[derive(Debug, Clone)]
#[allow(dead_code)] // the UDP sink is used by the transport test
pub enum Sink {
    /// Write bare MPEG-TS to a file, for validation.
    File(String),
    /// Send RTP over UDP.
    Udp { host: String, port: u16 },
}

/// The encoders that are actually installed.
pub fn available_encoders() -> Vec<Encoder> {
    let mut found = Vec::new();
    for encoder in ENCODER_PREFERENCE {
        let names: &[&str] = match encoder {
            Encoder::Vaapi => &["vah264enc", "vaapih264enc"],
            Encoder::X264 => &["x264enc"],
            Encoder::OpenH264 => &["openh264enc"],
            Encoder::Auto => &[],
        };
        if names
            .iter()
            .any(|name| gst::ElementFactory::find(name).is_some())
        {
            found.push(*encoder);
        }
    }
    found
}

/// Resolve the encoder to use, honouring an explicit preference.
pub fn resolve_encoder(preference: Encoder) -> Option<Encoder> {
    if preference != Encoder::Auto {
        let names: &[&str] = match preference {
            Encoder::Vaapi => &["vah264enc", "vaapih264enc"],
            Encoder::X264 => &["x264enc"],
            Encoder::OpenH264 => &["openh264enc"],
            Encoder::Auto => &[],
        };
        return names
            .iter()
            .find(|name| gst::ElementFactory::find(name).is_some())
            .map(|_| preference);
    }
    available_encoders().first().copied()
}

/// A built pipeline.
pub struct Pipeline {
    pub pipeline: gst::Pipeline,
    pub encoder: Encoder,
    pub encoder_element: String,
}

/// Build the capture, encode and mux pipeline.
///
/// `sink` decides the transport: a file gets bare MPEG-TS so it can be
/// validated with `ffprobe`, a UDP destination gets RTP.
pub fn build(profile: &Profile, sink: &Sink) -> Result<Pipeline> {
    gst::init().ok();

    let pipeline = gst::Pipeline::new();
    let encoder_choice = resolve_encoder(profile.encoder)
        .ok_or_else(|| Error::Other("no H.264 encoder is installed".to_string()))?;

    // --- capture ---
    //
    // The chain is: ximagesrc -> videoscale -> size -> videoconvert ->
    // videorate -> queue.
    //
    // `videoscale` has to be explicit: `videoconvert` on its own refuses
    // the size negotiation, and the reference display is an unusual
    // 1821x1024 at 25 fps, so the scale is not an integer factor.
    let capture = if profile.test_pattern {
        // A generated pattern needs no display, so the whole path can be
        // tested on a build server.
        let pattern = gst::ElementFactory::make("videotestsrc").build()?;
        set_bool(&pattern, "is-live", true);
        pattern
    } else {
        let screen = gst::ElementFactory::make("ximagesrc").build()?;
        set_bool(&screen, "use-damage", false);
        set_bool(&screen, "show-pointer", false);
        screen
    };

    let scale = gst::ElementFactory::make("videoscale").build()?;

    // The sink's advertised resolution.
    let size = gst::ElementFactory::make("capsfilter").build()?;
    let caps = gst::Caps::builder("video/x-raw")
        .field("width", profile.width)
        .field("height", profile.height)
        .build();
    set_caps(&size, "caps", &caps);

    let convert = gst::ElementFactory::make("videoconvert").build()?;

    // The frame rate is imposed by a capsfilter *after* videorate: the
    // fixed rate propagates upstream, and videorate duplicates or drops
    // frames to match it. Duplicating matters for more than the rate: a
    // static screen produces almost no frames, and without a steady cadence
    // the PCR gap exceeds the 100 ms the specification allows.
    let rate = if profile.framerate > 0 {
        let rate = gst::parse::launch(&format!(
            "videorate max-rate={} drop-only=false",
            profile.framerate
        ))
        .map_err(|e| Error::Other(format!("building videorate failed: {e}")))?;
        let cadence = gst::ElementFactory::make("capsfilter").build()?;
        let cadence_caps = gst::Caps::builder("video/x-raw")
            .field("framerate", gst::Fraction::new(profile.framerate, 1))
            .build();
        cadence.set_property("caps", cadence_caps);
        Some((rate, cadence))
    } else {
        None
    };

    // A leaky queue drops frames instead of building latency.
    //
    // `leaky` is a GEnum and the GStreamer Rust bindings do not generate
    // `GstQueueLeaky`, so the value is set from its string name.
    let queue = gst::ElementFactory::make("queue").build()?;
    set_enum(&queue, "leaky", "downstream");
    set_number(&queue, "max-size-buffers", 1);

    // --- encode ---
    let (encoder_el, encoder_kind) = make_encoder(encoder_choice)?;
    configure_encoder(&encoder_el, profile, encoder_kind);

    let parse = gst::ElementFactory::make("h264parse").build()?;

    // --- mux ---
    let mux = gst::ElementFactory::make("mpegtsmux").build()?;
    // Seven TS packets per datagram, for UDP streaming.
    set_number(&mux, "alignment", 7);
    // The WFD PIDs are chosen by the *request pad names* below, not by a
    // property: `sink_4113` is 0x1011 and `sink_4352` is 0x1100. The PMT
    // and PCR PIDs come from the `prog-map` structure instead: without it
    // the PMT lands on 0x20 and the PCR on the first video PID, which is
    // the gap issue #13 tracked. With it, the PMT is 0x0100 and the PCR
    // gets its own PID, 0x1000, as the specification asks.
    if mux.find_property("prog-map").is_some() {
        mux.set_property("prog-map", wfd_prog_map());
    }

    for element in [
        &capture,
        &scale,
        &size,
        &convert,
        &queue,
        &encoder_el,
        &parse,
        &mux,
    ] {
        pipeline.add(element)?;
    }
    if let Some((rate, cadence)) = &rate {
        pipeline.add(rate)?;
        pipeline.add(cadence)?;
    }

    let video_pad = mux
        .request_pad_simple(VIDEO_PAD)
        .ok_or_else(|| Error::Other(format!("mpegtsmux has no {VIDEO_PAD} request pad")))?;

    capture.link(&scale)?;
    scale.link(&size)?;
    match &rate {
        Some((rate, cadence)) => {
            size.link(rate)?;
            rate.link(cadence)?;
            cadence.link(&convert)?;
            convert.link(&queue)?;
        }
        None => {
            size.link(&convert)?;
            convert.link(&queue)?;
        }
    }
    queue.link(&encoder_el)?;
    encoder_el.link(&parse)?;
    let parse_src = parse
        .static_pad("src")
        .ok_or_else(|| Error::Other("h264parse has no src pad".to_string()))?;
    parse_src.link(&video_pad)?;

    // --- audio ---
    if profile.audio {
        // The element is `pulsesrc`; `pulseaudio` is the plugin name, not
        // an element, and the GStreamer PulseAudio device provider does not
        // enumerate on PipeWire, so the source has to be named explicitly.
        let source = gst::ElementFactory::make("pulsesrc").build()?;
        source.set_property("device", &profile.audio_device);
        let convert = gst::ElementFactory::make("audioconvert").build()?;
        let resample = gst::ElementFactory::make("audioresample").build()?;
        let encode = gst::ElementFactory::make("avenc_aac").build()?;
        set_number(&encode, "bitrate", 128_000);
        let audio_pad = mux
            .request_pad_simple(AUDIO_PAD)
            .ok_or_else(|| Error::Other(format!("mpegtsmux has no {AUDIO_PAD} request pad")))?;
        for element in [&source, &convert, &resample, &encode] {
            pipeline.add(element)?;
        }
        source.link(&convert)?;
        convert.link(&resample)?;
        resample.link(&encode)?;
        let encode_src = encode
            .static_pad("src")
            .ok_or_else(|| Error::Other("the audio encoder has no src pad".to_string()))?;
        encode_src.link(&audio_pad)?;
    }

    // --- transport ---
    match sink {
        Sink::File(path) => {
            let sink_element = gst::ElementFactory::make("filesink").build()?;
            set_str(&sink_element, "location", path);
            pipeline.add(&sink_element)?;
            mux.link(&sink_element)?;
        }
        Sink::Udp { host, port } => {
            let payloader = gst::ElementFactory::make("rtpmp2tpay").build()?;
            set_number(&payloader, "pt", RTP_PAYLOAD_TYPE as u32);
            set_number(&payloader, "mtu", RTP_MTU);
            let sink_element = gst::ElementFactory::make("udpsink").build()?;
            set_str(&sink_element, "host", host);
            set_number(&sink_element, "port", *port as u32);
            pipeline.add(&payloader)?;
            pipeline.add(&sink_element)?;
            mux.link(&payloader)?;
            payloader.link(&sink_element)?;
        }
    }

    Ok(Pipeline {
        pipeline,
        encoder: encoder_kind,
        encoder_element: encoder_el
            .factory()
            .map(|f| f.name().to_string())
            .unwrap_or_else(|| "unknown".to_string()),
    })
}

/// Create the encoder element, including the legacy VA-API fallback.
fn make_encoder(choice: Encoder) -> Result<(gst::Element, Encoder)> {
    let names: &[&str] = match choice {
        Encoder::Vaapi => &["vah264enc", "vaapih264enc"],
        Encoder::X264 => &["x264enc"],
        Encoder::OpenH264 => &["openh264enc"],
        Encoder::Auto => &[],
    };
    for name in names {
        if let Ok(element) = gst::ElementFactory::make(name).build() {
            let choice = if *name == "x264enc" {
                Encoder::X264
            } else if name.contains("h264enc") && name.contains("va") {
                Encoder::Vaapi
            } else {
                Encoder::OpenH264
            };
            return Ok((element, choice));
        }
    }
    Err(Error::Other("no H.264 encoder is installed".to_string()))
}

/// Set a boolean property, if the element has one of that type.
fn set_bool(element: &gst::Element, name: &str, value: bool) {
    if has_type(element, name, glib::Type::BOOL) {
        element.set_property(name, value);
    }
}

/// Set a numeric property, whatever its signedness.
///
/// The same property is signed in one GStreamer version and unsigned in
/// another - `udpsink`'s port is the one that bit us - so a number is set
/// as whichever type the element actually declares.
fn set_number(element: &gst::Element, name: &str, value: u32) {
    if has_type(element, name, glib::Type::U32) {
        element.set_property(name, value);
    } else if has_type(element, name, glib::Type::I32) {
        element.set_property(name, value as i32);
    }
}

/// Set a caps property, if the element has one.
fn set_caps(element: &gst::Element, name: &str, caps: &gst::Caps) {
    if element.find_property(name).is_none() {
        return;
    }
    element.set_property(name, caps);
}

/// Set a string property, if the element has one.
fn set_str(element: &gst::Element, name: &str, value: &str) {
    if has_type(element, name, glib::Type::STRING) {
        element.set_property(name, value);
    }
}

/// Set an enumerated property by its name, if the element has it.
fn set_enum(element: &gst::Element, name: &str, value: &str) {
    if element.find_property(name).is_none() {
        return;
    }
    element.set_property_from_str(name, value);
}

/// Whether the element has a property of exactly that type.
fn has_type(element: &gst::Element, name: &str, expected: glib::Type) -> bool {
    element
        .find_property(name)
        .map(|spec| spec.value_type() == expected)
        .unwrap_or(false)
}

/// Apply the settings the WFD specification and the measurements require.
fn configure_encoder(element: &gst::Element, profile: &Profile, choice: Encoder) {
    match choice {
        Encoder::OpenH264 => {
            // openh264enc takes the bitrate in bits per second. The rate
            // control mode is an enumeration, so it is set by name.
            set_number(element, "bitrate", profile.bitrate_bps);
            set_enum(element, "rate-control", "bitrate");
        }
        Encoder::X264 => {
            // x264enc takes the bitrate in kbit/s, and its B-frame setting
            // is a *count*: WFD forbids B-frames, so it is zero.
            set_number(element, "bitrate", profile.bitrate_bps / 1000);
            set_number(element, "bframes", 0);
            set_bool(element, "sliced-threads", true);
            set_bool(element, "byte-stream", true);
            set_bool(element, "aud", true);
            set_number(element, "key-int-max", profile.framerate as u32);
            set_enum(element, "tune", "zerolatency");
        }
        Encoder::Vaapi => {
            // Both VA-API encoders take the bitrate in kbit/s.
            set_number(element, "bitrate", profile.bitrate_bps / 1000);
            set_number(element, "key-int-max", profile.framerate as u32);
            set_bool(element, "b-frames", false);
        }
        Encoder::Auto => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_a_property_that_does_not_exist_is_harmless() {
        gst::init().ok();
        let queue = gst::ElementFactory::make("queue").build().unwrap();
        // A property the element does not have.
        set_number(&queue, "no-such-property", 1);
        set_bool(&queue, "no-such-property", true);
        set_number(&queue, "no-such-property", 1);
        set_str(&queue, "no-such-property", "x");
        // A property that exists, with the right type.
        set_number(&queue, "max-size-buffers", 1);
        // A property that exists, with the wrong type: this must be skipped
        // rather than panic, because the encoders disagree about their
        // property types.
        set_number(&queue, "leaky", 2);
    }

    #[test]
    fn the_wfd_pid_map_matches_the_specification() {
        assert_eq!(PID_PMT, 0x0100);
        assert_eq!(PID_PCR, 0x1000);
        assert_eq!(PID_VIDEO, 0x1011);
        assert_eq!(PID_AUDIO, 0x1100);
        // The request pad names are the decimal PIDs.
        assert_eq!(VIDEO_PAD, "sink_4113");
        assert_eq!(AUDIO_PAD, "sink_4352");
    }

    #[test]
    fn rtp_geometry_fits_a_ethernet_mtu() {
        // Seven TS packets plus RTP (12), UDP (8) and IPv4 (20).
        let bytes = 7 * 188 + 12 + 8 + 20;
        assert_eq!(bytes, 1356);
        assert!(bytes < 1500);
    }

    #[test]
    fn prog_map_carries_the_wfd_pids() {
        gst::init().ok();
        // The field types are part of the contract: the muxer reads the
        // PMT PID as an unsigned int and the PCR PID as a signed int, and
        // a mistyped field is silently ignored.
        let map = wfd_prog_map();
        assert_eq!(PROGRAM_NUMBER, 1);
        assert_eq!(map.get::<u32>("PMT_1"), Ok(PID_PMT as u32));
        assert_eq!(map.get::<i32>("PCR_1"), Ok(PID_PCR));
        // A key for any other program number must not be present: the
        // muxer would ignore it, and the test would then pass while the
        // stream still carried the PCR on the video PID.
        assert!(map.get::<u32>("PMT_0").is_err());
        assert!(map.get::<i32>("PCR_0").is_err());
    }

    #[test]
    fn build_sets_the_wfd_prog_map_on_the_muxer() {
        // Building the pipeline needs an encoder, which CI installs
        // (gstreamer1.0-plugins-ugly and -bad); it does not run the
        // pipeline, so this stays fast and hardware-free.
        let profile = Profile {
            test_pattern: true,
            audio: false,
            ..Default::default()
        };
        let sink = Sink::File(
            std::env::temp_dir()
                .join("aethercast-pcr-pid-test.ts")
                .to_string_lossy()
                .into_owned(),
        );
        let built = build(&profile, &sink).expect("the pipeline builds");
        let mux = built
            .pipeline
            .iterate_elements()
            .find(|e| e.factory().is_some_and(|f| f.name() == "mpegtsmux"))
            .expect("the pipeline has an mpegtsmux element");
        let map = mux.property::<gst::Structure>("prog-map");
        assert_eq!(map.get::<u32>("PMT_1"), Ok(PID_PMT as u32));
        assert_eq!(map.get::<i32>("PCR_1"), Ok(PID_PCR));
    }

    #[test]
    fn resolves_an_installed_encoder() {
        // GStreamer has to be initialised before any element is looked up.
        gst::init().ok();
        // openh264 is present in every GStreamer installation, so a
        // resolution must always succeed in a built environment.
        let encoder = resolve_encoder(Encoder::Auto);
        assert!(encoder.is_some(), "no H.264 encoder found");
    }
}

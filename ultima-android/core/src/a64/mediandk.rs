//! libmediandk: AMediaCodec, AMediaFormat, AMediaExtractor, AMediaMuxer and AImageReader. What they do is what the Java classes of the same names
//! do, so each function goes to java/tinydroid/Ndk.java with its number and its arguments as they are.
use super::hle::*;
use super::proc::*;
use crate::vm::*;

/// In the order of the numbers in Ndk.call. D: the third argument is a floating point number.
const FNS: &[(&str, bool)] = &[
    ("AMediaFormat_new", false), ("AMediaFormat_delete", false), ("AMediaFormat_toString", false), ("AMediaFormat_getInt32", false), ("AMediaFormat_getInt64", false), ("AMediaFormat_getFloat", false), ("AMediaFormat_getSize", false), ("AMediaFormat_getBuffer", false),
    ("AMediaFormat_getString", false), ("AMediaFormat_setInt32", false), ("AMediaFormat_setInt64", false), ("AMediaFormat_setFloat", true), ("AMediaFormat_setString", false), ("AMediaFormat_setBuffer", false), ("AMediaFormat_getDouble", false), ("AMediaFormat_getRect", false),
    ("AMediaFormat_setDouble", true), ("AMediaFormat_setSize", false), ("AMediaFormat_setRect", false), ("AMediaFormat_clear", false), ("AMediaFormat_copy", false),
    ("AMediaCodec_createCodecByName", false), ("AMediaCodec_createDecoderByType", false), ("AMediaCodec_createEncoderByType", false), ("AMediaCodec_delete", false), ("AMediaCodec_configure", false), ("AMediaCodec_start", false), ("AMediaCodec_stop", false), ("AMediaCodec_flush", false),
    ("AMediaCodec_getInputBuffer", false), ("AMediaCodec_getOutputBuffer", false), ("AMediaCodec_dequeueInputBuffer", false), ("AMediaCodec_queueInputBuffer", false), ("AMediaCodec_dequeueOutputBuffer", false), ("AMediaCodec_getOutputFormat", false), ("AMediaCodec_getInputFormat", false),
    ("AMediaCodec_getBufferFormat", false), ("AMediaCodec_releaseOutputBuffer", false), ("AMediaCodec_releaseOutputBufferAtTime", false), ("AMediaCodec_setOutputSurface", false), ("AMediaCodec_setParameters", false), ("AMediaCodec_getName", false), ("AMediaCodec_releaseName", false),
    ("AMediaCodec_setAsyncNotifyCallback", false), ("AMediaCodec_createInputSurface", false), ("AMediaCodec_createPersistentInputSurface", false), ("AMediaCodec_setInputSurface", false), ("AMediaCodec_signalEndOfInputStream", false),
    ("AMediaExtractor_new", false), ("AMediaExtractor_delete", false), ("AMediaExtractor_setDataSourceFd", false), ("AMediaExtractor_setDataSource", false), ("AMediaExtractor_getTrackCount", false), ("AMediaExtractor_getTrackFormat", false), ("AMediaExtractor_getFileFormat", false),
    ("AMediaExtractor_selectTrack", false), ("AMediaExtractor_unselectTrack", false), ("AMediaExtractor_readSampleData", false), ("AMediaExtractor_getSampleFlags", false), ("AMediaExtractor_getSampleTrackIndex", false), ("AMediaExtractor_getSampleTime", false), ("AMediaExtractor_getSampleSize", false),
    ("AMediaExtractor_advance", false), ("AMediaExtractor_seekTo", false), ("AMediaExtractor_getCachedDuration", false), ("AMediaExtractor_getSampleFormat", false),
    ("AImageReader_new", false), ("AImageReader_newWithUsage", false), ("AImageReader_delete", false), ("AImageReader_getWindow", false), ("AImageReader_getWidth", false), ("AImageReader_getHeight", false), ("AImageReader_getFormat", false), ("AImageReader_getMaxImages", false),
    ("AImageReader_acquireNextImage", false), ("AImageReader_acquireLatestImage", false), ("AImageReader_acquireNextImageAsync", false), ("AImageReader_acquireLatestImageAsync", false), ("AImageReader_setImageListener", false), ("AImageReader_setBufferRemovedListener", false),
    ("AImage_delete", false), ("AImage_deleteAsync", false), ("AImage_getWidth", false), ("AImage_getHeight", false), ("AImage_getFormat", false), ("AImage_getCropRect", false), ("AImage_getTimestamp", false), ("AImage_getNumberOfPlanes", false),
    ("AImage_getPlanePixelStride", false), ("AImage_getPlaneRowStride", false), ("AImage_getPlaneData", false), ("AImage_getHardwareBuffer", false),
    ("AMediaMuxer_new", false), ("AMediaMuxer_delete", false), ("AMediaMuxer_setLocation", false), ("AMediaMuxer_setOrientationHint", false), ("AMediaMuxer_addTrack", false), ("AMediaMuxer_start", false), ("AMediaMuxer_stop", false), ("AMediaMuxer_writeSampleData", false),
];
/// What a constant with the name of a key holds: the address of the key. Most keys are their name in small letters.
pub fn key(name: &str) -> Option<u64> {
    let k = name.strip_prefix("AMEDIAFORMAT_KEY_")?;
    let k = match k {
        "AAC_DRC_ATTENUATION_FACTOR" => "aac-drc-cut-level".into(), "AAC_DRC_BOOST_FACTOR" => "aac-drc-boost-level".into(), "AAC_DRC_TARGET_REFERENCE_LEVEL" => "aac-target-ref-level".into(), "AAC_MAX_OUTPUT_CHANNEL_COUNT" => "aac-max-output-channel_count".into(),
        "BIT_RATE" => "bitrate".into(), "MAX_BIT_RATE" => "max-bitrate".into(), "DISPLAY_CROP" => "crop".into(), "DURATION" => "durationUs".into(), "TIME_US" => "timeUs".into(), "TARGET_TIME" => "targetTime".into(), "ROTATION" => "rotation-degrees".into(),
        "PUSH_BLANK_BUFFERS_ON_STOP" => "push-blank-buffers-on-shutdown".into(), "TEMPORAL_LAYERING" => "ts-schema".into(), "GRID_COLUMNS" => "grid-cols".into(),
        k => k.to_ascii_lowercase().replace('_', "-"),
    };
    Some(std::ffi::CString::new(k).unwrap().into_raw() as usize as u64)
}
fn call(vm: &mut Vm, c: &mut Ctx, op: u32) -> NRes {
    let k = super::jni::ready(vm, "Ltinydroid/Ndk;")?;
    let m = vm.method(k, "call", "(IJJJJJJ)J");
    let mut a = vec![op];
    for i in 0..6 { let x = if i == 2 && FNS[op as usize].1 { if FNS[op as usize].0.ends_with("Float") { c.cpu.v[0][0] & 0xffff_ffff } else { c.cpu.v[0][0] } } else { c.cpu.x[i] }; a.push(x as u32); a.push((x >> 32) as u32); }
    Err(Trap::call(m, &a).then(|vm, _, r| { let c = vm.ctx().unwrap(); c.cpu.w(0, r.unwrap_or(-10000i64 as u64)); Ok(0) }, &[], 0).catching().retry())
}
fn go(vm: &mut Vm, c: &mut Ctx) -> NRes {
    let n = name(unsafe { *((c.cpu.pc - 4) as usize as *const u32) >> 5 & 0xffff } as u16);
    let op = FNS.iter().position(|f| f.0 == n).unwrap() as u32;
    // first of all: what this may have to run is not followed by a second try later on
    super::jni::ready(vm, "Ltinydroid/Ndk;")?;
    if vm.t().peer != 0 { return call(vm, c, op); }
    // the Java side waits and makes handlers, for which it has to be a thread of Java's, too
    super::jni::with_java(vm, c, op, |vm, op| { let c: *mut Ctx = vm.ctx().unwrap(); call(vm, unsafe { &mut *c }, op) })
}
pub fn functions(r: &mut dyn Table) { for (n, _) in FNS { r.f(n, go); } }
pub fn register(n: &mut Nats) {
    n.class("Ltinydroid/Ndk;");
    // what a Surface of Java holds, for the window of native code
    n.n("surface", |_, a| Ok(crate::handle(super::ndk::window_surface(a.j(0) as u64))));
    // for AImageReader: the window of its Surface, the end of that, somebody's function, and what native code calls a HardwareBuffer
    n.n("windowOf", |vm, a| Ok(super::ndk::window_for(vm, a.r(0))));
    n.n("leave", |_, a| { super::ndk::window_release(a.j(0) as u64); Ok(0) });
    n.n("tell", |vm, a| super::proc::call(vm, a.j(0) as u64, &[a.j(2) as u64, a.j(4) as u64], |_, _, _| Ok(0), &[]));
    n.n("hard", |vm, a| Ok(crate::fw::hard::hard(vm, a.r(0)).map_or(0, |h| std::rc::Rc::as_ptr(h) as u64)));
}

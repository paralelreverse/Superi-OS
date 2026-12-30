// Some texts follow Android (Apache-2.0), see NOTICE
//! Parts that phones have and this device does not: apps ask for them, get none and go on.
use crate::natives::lang::err;
use crate::vm::*;

pub fn register(n: &mut Nats) {
    n.class("Landroid/hardware/SystemSensorManager;");
    for s in ["nativeCreateDirectChannel", "nativeConfigDirectChannel"] { n.n(s, |_, _| Ok(0)); }
    n.n("nativeSetOperationParameter", |_, _| Ok(-1i32 as u32 as u64));
    n.class("Landroid/hardware/SystemSensorManager$BaseEventQueue;");
    for s in ["nativeInitBaseEventQueue", "nativeEnableSensor", "nativeDisableSensor", "nativeDestroySensorEventQueue", "nativeFlushSensor", "nativeInjectSensorData"] { n.n(s, |_, _| Ok(0)); }
    // none: which volume belongs to what sounds is then said by the usual table (AudioAttributes)
    n.class("Landroid/media/audiopolicy/AudioProductStrategy;"); n.n("native_list_audio_product_strategies", |_, _| Ok(0));
    n.class("Landroid/media/audiopolicy/AudioVolumeGroup;"); n.n("native_list_audio_volume_groups", |_, _| Ok(0));
    // nobody else plays or records anything
    n.class("Landroid/media/AudioSystem;");
    for s in ["isStreamActiveRemotely", "isSourceActive"] { n.n(s, |_, _| Ok(0)); }
    n.n("listAudioPorts", |vm, a| { let c = vm.boot("Ltinydroid/Small;"); let m = vm.method(c, "ports", "(Ljava/util/ArrayList;[I)I"); Err(Trap::call(m, &[a.r(0), a.r(1)])) });
    n.n("listAudioPatches", |vm, a| { vm.heap.w32(a.r(1), 8, 1); Ok(0) });
    // (the groups of volumes never change)
    n.class("Landroid/media/audiopolicy/AudioVolumeGroupChangeHandler;");
    for s in ["native_setup", "native_finalize"] { n.n(s, |_, _| Ok(0)); }
    n.class("Landroid/media/AudioPortEventHandler;");
    for s in ["native_setup", "native_finalize"] { n.n(s, |_, _| Ok(0)); }
    n.class("Landroid/hardware/Camera;");
    n.n("getNumberOfCameras", |_, _| Ok(0));
    n.n("_getCameraInfo", |_, _| err("Ljava/lang/RuntimeException;", "Fail to get camera info"));
    // nothing to record with either: it can be set up, but does not begin
    n.class("Landroid/media/MediaRecorder;");
    for s in ["native_init", "native_setup", "native_reset", "native_finalize", "release", "setParameter", "setAudioSource", "setVideoSource", "setOutputFormat", "setAudioEncoder", "setVideoEncoder", "setVideoSize", "setVideoFrameRate", "setMaxDuration", "setMaxFileSize", "_setOutputFile", "getMaxAmplitude", "setPrivacySensitive", "isPrivacySensitive"] { n.n(s, |_, _| Ok(0)); }
    n.n("_prepare", |_, _| err("Ljava/io/IOException;", "prepare failed."));
    for s in ["start", "stop", "pause", "resume", "getSurface"] { n.n(s, |_, _| err("Ljava/lang/IllegalStateException;", "nothing is being recorded")); }
    // no way to play what is locked: apps hear of no scheme, and those that want one all the same are told so
    n.class("Landroid/media/MediaDrm;");
    for s in ["native_init", "native_release", "isCryptoSchemeSupportedNative"] { n.n(s, |_, _| Ok(0)); }
    n.n("getSupportedCryptoSchemesNative", |vm, _| Ok(vm.arr_bytes(&[]) as u64));
    n.n("native_setup", |_, _| err("Landroid/media/UnsupportedSchemeException;", "Failed to instantiate drm object."));
    for s in ["getPropertyString", "getPropertyByteArray", "openSession"] { n.n(s, |_, _| err("Ljava/lang/IllegalStateException;", "MediaDrm obj is null")); }
    n.class("Landroid/media/MediaCrypto;");
    for s in ["native_init", "native_finalize", "isCryptoSchemeSupportedNative"] { n.n(s, |_, _| Ok(0)); }
    n.n("native_setup", |_, _| err("Landroid/media/MediaCryptoException;", "Failed to instantiate crypto object."));
    // there is one network, so it does not matter which one a process or a socket is bound to
    n.class("Landroid/net/NetworkUtils;");
    n.n("getBoundNetworkForProcess", |vm, _| Ok(vm.ext.fw.bound as u64));
    n.n("bindProcessToNetwork", |vm, a| { vm.ext.fw.bound = a.u(0); Ok(1) });
    for s in ["bindProcessToNetworkForHostResolution", "protectFromVpn", "queryUserAccess"] { n.n(s, |_, _| Ok(1)); }
    n.n("bindSocketToNetwork", |_, _| Ok(0));
    for s in ["resNetworkSend", "resNetworkQuery", "resNetworkResult", "resNetworkCancel", "getDnsNetwork"] { n.n(s, |vm, a| super::codec::ours(vm, a, "Ltinydroid/Names;")); }
    n.class("Ltinydroid/Radio;");
    n.n("servers", |vm, _| { let s = vm.host.servers(); Ok(vm.str_new(&s) as u64) });
    n.class("Ltinydroid/Vpn;");
    n.n("open", |vm, a| { let fd = vm.ext.files.add(crate::vfs::OpenFile { kind: crate::vfs::FKind::Tun, pos: 0, flags: 2 | if a.z(0) { 0 } else { crate::vfs::O_NONBLOCK }, path: "/dev/tun".into() }); Ok(crate::natives::io::new_fd(vm, fd) as u64) });
    n.n("there", |vm, _| Ok(vm.ext.files.fds.iter().flatten().any(|f| matches!(f.borrow().kind, crate::vfs::FKind::Tun)) as u64));
}

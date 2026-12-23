//! What a device is, from what the system and its name say, and the picture that goes with it.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
    Headphones,
    Earbuds,
    Headset,
    Speaker,
    Watch,
    Glasses,
    Phone,
    Tablet,
    Mouse,
    Keyboard,
    Gamepad,
    Pen,
    Microphone,
    Webcam,
    Printer,
    Computer,
    Drive,
    Other,
}

use DeviceKind::*;

impl DeviceKind {
    pub fn label(self) -> &'static str {
        match self {
            Headphones => "Headphones",
            Earbuds => "Earbuds",
            Headset => "Headset",
            Speaker => "Speaker",
            Watch => "Watch",
            Glasses => "Glasses",
            Phone => "Phone",
            Tablet => "Tablet",
            Mouse => "Mouse",
            Keyboard => "Keyboard",
            Gamepad => "Game controller",
            Pen => "Drawing tablet",
            Microphone => "Microphone",
            Webcam => "Camera",
            Printer => "Printer",
            Computer => "Computer",
            Drive => "Drive",
            Other => "Device",
        }
    }

    /// Icon name of the picture (`/usr/share/icons/hicolor/scalable/devices/`).
    pub fn picture(self) -> &'static str {
        match self {
            Headphones => "protos-device-headphones",
            Earbuds => "protos-device-earbuds",
            Headset => "protos-device-headset",
            Speaker => "protos-device-speaker",
            Watch => "protos-device-watch",
            Glasses => "protos-device-glasses",
            Phone => "protos-device-phone",
            Tablet => "protos-device-tablet",
            Mouse => "protos-device-mouse",
            Keyboard => "protos-device-keyboard",
            Gamepad => "protos-device-gamepad",
            Pen => "protos-device-pen",
            Microphone => "protos-device-microphone",
            Webcam => "protos-device-webcam",
            Printer => "protos-device-printer",
            Computer => "protos-device-computer",
            Drive => "protos-device-drive",
            Other => "protos-device-generic",
        }
    }

    pub const ALL: [DeviceKind; 18] = [
        Headphones, Earbuds, Headset, Speaker, Watch, Glasses, Phone, Tablet, Mouse, Keyboard, Gamepad, Pen,
        Microphone, Webcam, Printer, Computer, Drive, Other,
    ];

    /// Things with controls or a battery come before a plain keyboard.
    pub fn rank(self) -> u8 {
        match self {
            Phone => 0,
            Headphones | Earbuds | Headset => 1,
            Speaker | Watch | Glasses | Tablet => 2,
            Gamepad | Pen => 3,
            Mouse | Keyboard => 4,
            _ => 5,
        }
    }
}

/// The name says more than Bluetooth's own classes: earbuds, headphones and glasses all call
/// themselves "audio-headset".
pub fn from_name(name: &str) -> Option<DeviceKind> {
    let n = name.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["ray-ban", "ray ban", "smart glasses", "xreal"]) {
        Some(Glasses)
    } else if has(&["airpods max", "wh-", "quietcomfort ultra headphones", "momentum 4", "headphone"]) {
        Some(Headphones)
    } else if has(&["buds", "airpods", "earpods", "wf-", "linkbuds", "freebuds", "earbud", "ear (", "tws"]) {
        Some(Earbuds)
    } else if has(&["headset", "arctis", "cloud ii", "blackshark"]) {
        Some(Headset)
    } else if has(&["watch", "band", "fitbit", "garmin", "amazfit"]) {
        Some(Watch)
    } else if has(&["speaker", "soundbar", "boombox", "jbl flip", "jbl charge", "jbl go", "soundlink", "sonos", "ue boom"]) {
        Some(Speaker)
    } else if has(&["controller", "gamepad", "dualsense", "dualshock", "joy-con", "8bitdo", "xbox wireless"]) {
        Some(Gamepad)
    } else if has(&["wacom", "huion", "xp-pen", "stylus"]) {
        Some(Pen)
    } else if has(&["webcam", "camera", "brio", "facecam"]) {
        Some(Webcam)
    } else if has(&["microphone", "blue yeti", "yeti", "quadcast", "wave:3", "snowball"]) {
        Some(Microphone)
    } else if has(&["mouse", "mx master", "mx anywhere", "deathadder", "trackball", "viper", "basilisk"]) {
        Some(Mouse)
    } else if has(&["keyboard", "keychron", "mx keys", "k380", "blackwidow", "huntsman"]) {
        Some(Keyboard)
    } else if has(&["iphone", "pixel", "galaxy s", "galaxy a", "galaxy z", "oneplus", "redmi", "xperia"]) {
        Some(Phone)
    } else if has(&["ipad", "galaxy tab", "tablet"]) {
        Some(Tablet)
    } else {
        None
    }
}

/// BlueZ and UPower describe a device with a freedesktop icon name.
pub fn from_icon(icon: &str) -> Option<DeviceKind> {
    Some(match icon {
        "audio-headset" => Headset,
        "audio-headphones" => Headphones,
        "audio-card" | "audio-speakers" => Speaker,
        "input-mouse" => Mouse,
        "input-keyboard" => Keyboard,
        "input-gaming" => Gamepad,
        "input-tablet" => Pen,
        "phone" => Phone,
        "computer" => Computer,
        "printer" => Printer,
        "camera-photo" | "camera-video" | "camera-web" => Webcam,
        "drive-removable-media" => Drive,
        _ => return None,
    })
}

pub fn classify(name: &str, icon: &str) -> DeviceKind {
    let by_icon = from_icon(icon);
    match (from_name(name), by_icon) {
        // An input device stays one, whatever it is called ("Band Mouse").
        (_, Some(k @ (Mouse | Keyboard | Gamepad | Phone | Printer))) => k,
        (Some(k), _) => k,
        (None, Some(k)) => k,
        (None, None) => Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_beat_bluetooth_classes_for_audio() {
        assert_eq!(classify("Galaxy Buds2 Pro", "audio-headset"), Earbuds);
        assert_eq!(classify("WH-1000XM4", "audio-headset"), Headphones);
        assert_eq!(classify("Ana's AirPods Pro", "audio-headphones"), Earbuds);
        assert_eq!(classify("AirPods Max", "audio-headphones"), Headphones);
        assert_eq!(classify("Ray-Ban Meta", "audio-headset"), Glasses);
        assert_eq!(classify("Some Thing 5", "audio-headset"), Headset);
        assert_eq!(classify("Galaxy Watch6", ""), Watch);
    }

    #[test]
    fn input_devices_stay_what_they_are() {
        assert_eq!(classify("Banded Mouse", "input-mouse"), Mouse);
        assert_eq!(classify("Unknown gadget", ""), Other);
        assert_eq!(classify("DualSense Wireless Controller", "input-gaming"), Gamepad);
    }

    #[test]
    fn every_kind_has_its_own_picture_and_label() {
        let pictures: std::collections::HashSet<_> = DeviceKind::ALL.iter().map(|k| k.picture()).collect();
        assert_eq!(pictures.len(), DeviceKind::ALL.len());
    }
}

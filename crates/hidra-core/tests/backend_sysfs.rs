mod common;

use std::path::Path;

use common::TempTestDir;
use hidra_core::backend::{NonHidBackend, NoopNonHidBackend, SysfsUsbBackend};
use hidra_core::model::DeviceProtocol;

fn link_or_copy_dir(target: &Path, link_path: &Path) {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link_path).unwrap();
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(link_path).unwrap();
        for entry in std::fs::read_dir(target).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                std::fs::copy(entry.path(), link_path.join(entry.file_name())).unwrap();
            }
        }
    }
}

#[test]
fn scans_symlinked_xinput_interface_and_extracts_usb_metadata() {
    let tmp = TempTestDir::new("symlinked-xinput");
    let real_dev = tmp.path().join("devices/pci0000:00/usb3/3-2/3-2.1");
    let real_iface = real_dev.join("3-2.1:1.0");
    std::fs::create_dir_all(&real_iface).unwrap();

    std::fs::write(real_dev.join("idVendor"), "2dc8\n").unwrap();
    std::fs::write(real_dev.join("idProduct"), "3106\n").unwrap();
    std::fs::write(real_dev.join("bcdDevice"), "0200\n").unwrap();
    std::fs::write(real_dev.join("manufacturer"), "8BitDo\n").unwrap();
    std::fs::write(
        real_dev.join("product"),
        "8BitDo Ultimate wireless Controller\n",
    )
    .unwrap();
    std::fs::write(real_dev.join("serial"), "ABC123\n").unwrap();

    std::fs::write(real_iface.join("bInterfaceClass"), "ff\n").unwrap();
    std::fs::write(real_iface.join("bInterfaceSubClass"), "5d\n").unwrap();
    std::fs::write(real_iface.join("bInterfaceProtocol"), "01\n").unwrap();

    let bus = tmp.path().join("bus");
    std::fs::create_dir_all(&bus).unwrap();
    let bus_dev = bus.join("3-2.1");
    let bus_iface = bus.join("3-2.1:1.0");
    link_or_copy_dir(&real_dev, &bus_dev);
    link_or_copy_dir(&real_iface, &bus_iface);

    let backend = SysfsUsbBackend::from_root(&bus);
    let devices = backend.enumerate().unwrap();

    assert_eq!(devices.len(), 1);
    let dev = &devices[0];
    let expected_canonical = std::fs::canonicalize(&real_dev).unwrap();
    assert!(dev.physical_key.ends_with("3-2.1"));
    assert_eq!(dev.physical_key, expected_canonical.to_string_lossy());
    assert_eq!(dev.path, bus_dev.to_string_lossy());
    assert_eq!(dev.vendor_id, 0x2dc8);
    assert_eq!(dev.product_id, 0x3106);
    assert_eq!(dev.bcd_device.as_deref(), Some("0200"));
    assert_eq!(dev.manufacturer.as_deref(), Some("8BitDo"));
    assert_eq!(
        dev.product.as_deref(),
        Some("8BitDo Ultimate wireless Controller")
    );
    assert_eq!(dev.serial_number.as_deref(), Some("ABC123"));
    assert_eq!(dev.protocol, DeviceProtocol::XInput);
}

#[test]
fn filters_non_xinput_interfaces_parses_uppercase_and_0x_hex_and_skips_malformed_entries() {
    let tmp = TempTestDir::new("filters-and-malformed");
    let bus = tmp.path().join("bus");
    std::fs::create_dir_all(&bus).unwrap();

    // (a) Valid XInput interface with uppercase and 0x hex, plus empty/whitespace optional fields (f)
    let dev_a = bus.join("1-2");
    let iface_a = bus.join("1-2:1.0");
    std::fs::create_dir_all(&dev_a).unwrap();
    std::fs::create_dir_all(&iface_a).unwrap();
    std::fs::write(dev_a.join("idVendor"), "045E\n").unwrap();
    std::fs::write(dev_a.join("idProduct"), "028E\n").unwrap();
    std::fs::write(dev_a.join("serial"), "   \n").unwrap();
    std::fs::write(dev_a.join("manufacturer"), "").unwrap();
    std::fs::write(dev_a.join("product"), " Controller ").unwrap();
    std::fs::write(iface_a.join("bInterfaceClass"), "0xFF\n").unwrap();
    std::fs::write(iface_a.join("bInterfaceSubClass"), "5D\n").unwrap();
    std::fs::write(iface_a.join("bInterfaceProtocol"), "0x01\n").unwrap();

    // Second valid XInput interface to verify deterministic lexicographic ordering
    let dev_z = bus.join("2-1");
    let iface_z = bus.join("2-1:1.0");
    std::fs::create_dir_all(&dev_z).unwrap();
    std::fs::create_dir_all(&iface_z).unwrap();
    std::fs::write(dev_z.join("idVendor"), "0x045e\n").unwrap();
    std::fs::write(dev_z.join("idProduct"), "0x02ea\n").unwrap();
    std::fs::write(iface_z.join("bInterfaceClass"), "ff\n").unwrap();
    std::fs::write(iface_z.join("bInterfaceSubClass"), "5d\n").unwrap();
    std::fs::write(iface_z.join("bInterfaceProtocol"), "01\n").unwrap();

    // (b) HID interface 03/00/00 -> skipped
    let dev_b = bus.join("1-3");
    let iface_b = bus.join("1-3:1.0");
    std::fs::create_dir_all(&dev_b).unwrap();
    std::fs::create_dir_all(&iface_b).unwrap();
    std::fs::write(dev_b.join("idVendor"), "046d\n").unwrap();
    std::fs::write(dev_b.join("idProduct"), "c092\n").unwrap();
    std::fs::write(iface_b.join("bInterfaceClass"), "03\n").unwrap();
    std::fs::write(iface_b.join("bInterfaceSubClass"), "00\n").unwrap();
    std::fs::write(iface_b.join("bInterfaceProtocol"), "00\n").unwrap();

    // (c) Xbox One GIP ff/47/d0 -> skipped
    let dev_c = bus.join("1-4");
    let iface_c = bus.join("1-4:1.0");
    std::fs::create_dir_all(&dev_c).unwrap();
    std::fs::create_dir_all(&iface_c).unwrap();
    std::fs::write(dev_c.join("idVendor"), "045e\n").unwrap();
    std::fs::write(dev_c.join("idProduct"), "0b12\n").unwrap();
    std::fs::write(iface_c.join("bInterfaceClass"), "ff\n").unwrap();
    std::fs::write(iface_c.join("bInterfaceSubClass"), "47\n").unwrap();
    std::fs::write(iface_c.join("bInterfaceProtocol"), "d0\n").unwrap();

    // (d) Entry without ':' even if it has interface files -> skipped
    let no_colon = bus.join("usb1");
    std::fs::create_dir_all(&no_colon).unwrap();
    std::fs::write(no_colon.join("bInterfaceClass"), "ff\n").unwrap();
    std::fs::write(no_colon.join("bInterfaceSubClass"), "5d\n").unwrap();
    std::fs::write(no_colon.join("bInterfaceProtocol"), "01\n").unwrap();

    // (e1) XInput interface with invalid hex in idVendor -> skipped without error
    let dev_e1 = bus.join("1-5");
    let iface_e1 = bus.join("1-5:1.0");
    std::fs::create_dir_all(&dev_e1).unwrap();
    std::fs::create_dir_all(&iface_e1).unwrap();
    std::fs::write(dev_e1.join("idVendor"), "zz\n").unwrap();
    std::fs::write(dev_e1.join("idProduct"), "028e\n").unwrap();
    std::fs::write(iface_e1.join("bInterfaceClass"), "ff\n").unwrap();
    std::fs::write(iface_e1.join("bInterfaceSubClass"), "5d\n").unwrap();
    std::fs::write(iface_e1.join("bInterfaceProtocol"), "01\n").unwrap();

    // (e2) XInput interface with missing idProduct -> skipped without error
    let dev_e2 = bus.join("1-6");
    let iface_e2 = bus.join("1-6:1.0");
    std::fs::create_dir_all(&dev_e2).unwrap();
    std::fs::create_dir_all(&iface_e2).unwrap();
    std::fs::write(dev_e2.join("idVendor"), "045e\n").unwrap();
    std::fs::write(iface_e2.join("bInterfaceClass"), "ff\n").unwrap();
    std::fs::write(iface_e2.join("bInterfaceSubClass"), "5d\n").unwrap();
    std::fs::write(iface_e2.join("bInterfaceProtocol"), "01\n").unwrap();

    let backend = SysfsUsbBackend::from_root(&bus);
    let devices = backend.enumerate().unwrap();

    assert_eq!(devices.len(), 2);

    assert_eq!(devices[0].path, dev_a.to_string_lossy());
    assert_eq!(
        devices[0].physical_key,
        std::fs::canonicalize(&dev_a).unwrap().to_string_lossy()
    );
    assert_eq!(devices[0].vendor_id, 0x045e);
    assert_eq!(devices[0].product_id, 0x028e);
    assert_eq!(devices[0].bcd_device, None);
    assert_eq!(devices[0].serial_number, None);
    assert_eq!(devices[0].manufacturer, None);
    assert_eq!(devices[0].product.as_deref(), Some("Controller"));
    assert_eq!(devices[0].protocol, DeviceProtocol::XInput);

    assert_eq!(devices[1].path, dev_z.to_string_lossy());
    assert_eq!(devices[1].vendor_id, 0x045e);
    assert_eq!(devices[1].product_id, 0x02ea);
    assert_eq!(devices[1].protocol, DeviceProtocol::XInput);
}

#[test]
fn scans_uvc_webcam_interface_and_ignores_video_streaming_and_audio() {
    let root = TempTestDir::new("uvc-webcam");
    let bus = root.path().join("bus");
    std::fs::create_dir_all(&bus).unwrap();

    let dev = bus.join("1-2");
    let uvc_control = bus.join("1-2:1.0");
    let uvc_stream = bus.join("1-2:1.1");
    let uac_control = bus.join("1-2:1.2");
    std::fs::create_dir_all(&dev).unwrap();
    std::fs::create_dir_all(&uvc_control).unwrap();
    std::fs::create_dir_all(&uvc_stream).unwrap();
    std::fs::create_dir_all(&uac_control).unwrap();

    std::fs::write(dev.join("idVendor"), "1bcf\n").unwrap();
    std::fs::write(dev.join("idProduct"), "28c4\n").unwrap();
    std::fs::write(dev.join("bcdDevice"), "0111\n").unwrap();
    std::fs::write(dev.join("manufacturer"), "HX  210107\n").unwrap();
    std::fs::write(dev.join("product"), "FHD Camera Microphone\n").unwrap();

    // UVC Video Control (0e/01/00) -> discovered
    std::fs::write(uvc_control.join("bInterfaceClass"), "0e\n").unwrap();
    std::fs::write(uvc_control.join("bInterfaceSubClass"), "01\n").unwrap();
    std::fs::write(uvc_control.join("bInterfaceProtocol"), "00\n").unwrap();

    // UVC Video Streaming (0e/02/00) and USB Audio (01/01/00) -> ignored
    std::fs::write(uvc_stream.join("bInterfaceClass"), "0e\n").unwrap();
    std::fs::write(uvc_stream.join("bInterfaceSubClass"), "02\n").unwrap();
    std::fs::write(uvc_stream.join("bInterfaceProtocol"), "00\n").unwrap();
    std::fs::write(uac_control.join("bInterfaceClass"), "01\n").unwrap();
    std::fs::write(uac_control.join("bInterfaceSubClass"), "01\n").unwrap();
    std::fs::write(uac_control.join("bInterfaceProtocol"), "00\n").unwrap();

    let devices = SysfsUsbBackend::from_root(&bus).enumerate().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].vendor_id, 0x1bcf);
    assert_eq!(devices[0].product_id, 0x28c4);
    assert_eq!(devices[0].bcd_device.as_deref(), Some("0111"));
    assert_eq!(devices[0].manufacturer.as_deref(), Some("HX  210107"));
    assert_eq!(devices[0].product.as_deref(), Some("FHD Camera Microphone"));
    assert_eq!(devices[0].protocol, DeviceProtocol::UsbVideo);
}

#[test]
fn returns_empty_for_missing_sysfs_root_and_noop_backend() {
    let missing =
        std::env::temp_dir().join(format!("hidra-sysfs-nonexistent-{}", std::process::id()));
    assert_eq!(
        SysfsUsbBackend::from_root(missing).enumerate(),
        Ok(Vec::new())
    );
    assert_eq!(NoopNonHidBackend.enumerate(), Ok(Vec::new()));
}

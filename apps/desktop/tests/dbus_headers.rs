#![cfg(target_os = "linux")]

use zbus::message::{Header, PrimaryHeader, Type};
use zbus::zvariant::{LE, Value, serialized::Context, to_bytes};

#[test]
fn optional_fields_preserve_known_fields_on_both_sides() {
    let primary = PrimaryHeader::new(Type::Signal, 0);
    let fields = vec![
        (2_u8, Value::from("org.example.Status")),
        (255, Value::from(17_u32)),
        (3, Value::from("Changed")),
    ];
    let wire = to_bytes(Context::new_dbus(LE, 0), &(primary, fields)).unwrap();
    let (header, used) = wire.deserialize::<Header<'_>>().unwrap();
    assert_eq!(used, wire.len());
    assert_eq!(header.interface().unwrap().as_str(), "org.example.Status");
    assert_eq!(header.member().unwrap().as_str(), "Changed");
}

#[test]
fn reserved_field_zero_stays_invalid() {
    let primary = PrimaryHeader::new(Type::Signal, 0);
    let fields = vec![(0_u8, Value::from(17_u32))];
    let wire = to_bytes(Context::new_dbus(LE, 0), &(primary, fields)).unwrap();
    assert!(wire.deserialize::<Header<'_>>().is_err());
}

#[test]
fn future_flags_preserve_known_bits() {
    let fields = (b'l', Type::Signal as u8, 0x82_u8, 1_u8, 0_u32, 1_u32);
    let wire = to_bytes(Context::new_dbus(LE, 0), &fields).unwrap();
    let (primary, _) = wire.deserialize::<PrimaryHeader>().unwrap();
    assert_eq!(primary.flags().bits(), 2);
}

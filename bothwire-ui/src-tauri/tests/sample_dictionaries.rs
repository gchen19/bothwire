//! The protocol dictionaries in `docs/samples/`, which people import or copy
//! from, decode traffic of the protocol each one describes. The vectors come from
//! the tests of the retired Swift app.

use app_lib::decoders::protocol_dictionary::{
    ProtocolDictionaryDecoder, ProtocolDictionaryDefinition,
};
use app_lib::decoders::{DecodedMessage, Direction, MessageColor, ProtocolDecoder};
use std::path::PathBuf;

fn sample(file: &str) -> ProtocolDictionaryDecoder {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/samples")
        .join(file);
    let definition = ProtocolDictionaryDefinition::load_from_path(&path)
        .unwrap_or_else(|e| panic!("{file}: {e}"));
    ProtocolDictionaryDecoder::new(definition)
}

/// Decode `data` with a new decoder and return its one message.
fn one(file: &str, data: &[u8], direction: Direction) -> DecodedMessage {
    let mut messages = sample(file).process(data, direction);
    assert_eq!(messages.len(), 1, "{file}: {messages:?}");
    messages.remove(0)
}

fn rx(file: &str, data: &[u8]) -> DecodedMessage {
    one(file, data, Direction::Rx)
}

fn field<'a>(message: &'a DecodedMessage, name: &str) -> &'a str {
    message
        .fields
        .iter()
        .find(|f| f.name == name)
        .map(|f| f.value.as_str())
        .unwrap_or_else(|| panic!("no field {name}: {message:?}"))
}

#[test]
fn at_modem_session() {
    let mut decoder = sample("at-modem.json");
    let session = [
        ("AT+CSQ\r\n", Direction::Tx, MessageColor::Cyan),
        ("+CSQ: 15,99\r\n", Direction::Rx, MessageColor::Green),
        ("OK\r\n", Direction::Rx, MessageColor::Green),
        ("AT+CREG=1\r\n", Direction::Tx, MessageColor::Green),
        ("+CREG: 1\r\n", Direction::Rx, MessageColor::Green),
        ("AT+CMGF=1\r\n", Direction::Tx, MessageColor::Magenta),
        ("+CPIN: READY\r\n", Direction::Rx, MessageColor::Yellow),
        ("+CME ERROR: 10\r\n", Direction::Rx, MessageColor::Red),
        ("ERROR\r\n", Direction::Rx, MessageColor::Red),
    ];
    let mut messages = Vec::new();
    for (text, direction, color) in session {
        let mut decoded = decoder.process(text.as_bytes(), direction);
        assert_eq!(decoded.len(), 1, "{text:?}: {decoded:?}");
        assert_eq!(decoded[0].color, color, "{text:?}");
        messages.append(&mut decoded);
    }
    assert!(messages[1].summary.contains("RSSI=15"), "{:?}", messages[1]);
    assert!(messages[1].summary.contains("BER=99 (Unknown)"));
    assert_eq!(messages[2].summary, "OK");
    assert!(field(&messages[4], "Stat").contains("Registered, home"));
    assert!(field(&messages[5], "Mode").contains("Text mode"));
    assert!(field(&messages[6], "Code").contains("SIM ready"));
    assert_eq!(field(&messages[7], "Code"), "10");
    assert_eq!(messages[8].summary, "Error: ERROR");

    // A rule for received lines does not match a sent one.
    let sent = one("at-modem.json", b"+CSQ: 15,99\r\n", Direction::Tx);
    assert!(!sent.summary.contains("RSSI"), "{}", sent.summary);
}

#[test]
fn nmea_gps() {
    let file = "nmea-gps.json";
    let gga = rx(
        file,
        b"$GPGGA,123519,4807.038,N,01131.000,E,1,08,0.9,545.4,M,47.0,M,,*47\r\n",
    );
    for part in ["4807.038", "01131.000", "1 (GPS Fix)", "Sats=08"] {
        assert!(gga.summary.contains(part), "{part}: {}", gga.summary);
    }
    assert_eq!(gga.color, MessageColor::Green);

    let rmc = rx(
        file,
        b"$GPRMC,123519,A,4807.038,N,01131.000,E,022.4,084.4,230394,003.1,W*6A\r\n",
    );
    for part in ["A (Active)", "Speed=022.4kn", "Course=084.4"] {
        assert!(rmc.summary.contains(part), "{part}: {}", rmc.summary);
    }
    assert_eq!(rmc.color, MessageColor::Cyan);

    let vtg = rx(file, b"$GPVTG,054.7,T,034.4,M,005.5,N,010.2,K*48\r\n");
    assert_eq!(field(&vtg, "CourseTrue"), "054.7");
    assert_eq!(field(&vtg, "SpeedKn"), "005.5");
}

#[test]
fn hl7_v2() {
    let file = "hl7v2.json";
    let msh = rx(
        file,
        b"MSH|^~\\&|SendingApp|SendingFac|ReceivingApp|ReceivingFac|20230101120000||ADT^A01|MSG001|P|2.5\r\n",
    );
    assert!(msh.summary.contains("ADT^A01"), "{}", msh.summary);
    assert!(msh.summary.contains("SendingApp"), "{}", msh.summary);
    assert_eq!(field(&msh, "Version"), "2.5");
    assert_eq!(msh.color, MessageColor::Cyan);

    let pid = rx(file, b"PID|1|12345|67890||Doe^John||19800101|M\r\n");
    assert!(pid.summary.contains("Doe^John"), "{}", pid.summary);
    assert!(field(&pid, "Sex").contains("Male"));
    assert_eq!(pid.color, MessageColor::Green);

    let obx = rx(
        file,
        b"OBX|1|NM|8310-5^Body Temperature||36.6|Cel|36.1-37.2|N\r\n",
    );
    for part in ["8310-5^Body Temperature", "36.6", "Cel"] {
        assert!(obx.summary.contains(part), "{part}: {}", obx.summary);
    }
    assert_eq!(field(&obx, "RefRange"), "36.1-37.2");
    assert_eq!(obx.color, MessageColor::Yellow);
}

#[test]
fn custom_sensor() {
    let file = "custom-sensor.json";
    let temperature = rx(file, b"TEMP: 23.5 C\r\n");
    assert!(temperature.summary.contains("23.5"));
    assert!(field(&temperature, "Unit").contains("Celsius"));
    assert_eq!(temperature.color, MessageColor::Green);
    assert!(rx(file, b"HUM: 65.2%\r\n").summary.contains("65.2"));
    assert!(rx(file, b"PRES: 1013.25\r\n").summary.contains("1013.25"));

    let ok = rx(file, b"STATUS: 0 All systems nominal\r\n");
    assert!(field(&ok, "Code").contains("OK"));
    assert_eq!(field(&ok, "Message"), "All systems nominal");
    assert_eq!(ok.color, MessageColor::Yellow);
    let fault = rx(file, b"STATUS: 2 Sensor fault on channel 3\r\n");
    assert!(field(&fault, "Code").contains("Error"));
}

#[test]
fn mqtt() {
    let file = "mqtt-iot.json";
    let connect = rx(file, b"\x10\x11\x00\x04MQTT\x04\x02\x00\x3C\x00\x05hello");
    assert!(connect.summary.contains("hello"), "{}", connect.summary);
    assert_eq!(field(&connect, "Protocol"), "MQTT");
    assert_eq!(field(&connect, "Level"), "4");
    assert_eq!(field(&connect, "Keep Alive"), "60");
    assert_eq!(field(&connect, "Client ID"), "hello");
    assert_eq!(connect.color, MessageColor::Green);

    let connack = rx(file, &[0x20, 0x02, 0x00, 0x00]);
    assert!(field(&connack, "Return Code").contains("Accepted"));

    // PINGREQ and PINGRESP in one read.
    let pings = sample(file).process(&[0xC0, 0x00, 0xD0, 0x00], Direction::Rx);
    assert_eq!(pings.len(), 2, "{pings:?}");
}

#[test]
fn protobuf_sensor() {
    let file = "protobuf-sensor.json";
    let warm = rx(file, &[0x05, 0x08, 0x4E, 0x10, 0x82, 0x01]);
    assert!(warm.summary.contains("temp=39"), "{}", warm.summary);
    assert!(warm.summary.contains("humidity=130"), "{}", warm.summary);
    let cold = rx(file, &[0x04, 0x08, 0x09, 0x10, 0x37]);
    assert!(cold.summary.contains("temp=-5"), "{}", cold.summary);
    assert!(cold.summary.contains("humidity=55"), "{}", cold.summary);
}

#[test]
fn xbee_api() {
    let file = "digi-xbee-api.json";
    // 7D 5E and 7D 5D are the escaped 7E and 7D.
    let stuffed = rx(file, &[0x7E, 0x08, 0x01, 0x7D, 0x5E, 0x7D, 0x5D, 0x7E]);
    assert!(
        stuffed.summary.contains("AT Command"),
        "{}",
        stuffed.summary
    );
    assert_eq!(stuffed.raw, "08 01 7E 7D");
    let plain = rx(file, &[0x7E, 0x08, 0x01, 0x44, 0x4C, 0x7E]);
    assert_eq!(field(&plain, "FrameID"), "1");
}

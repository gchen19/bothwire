import XCTest
@testable import MacTerm

final class SerialPortConfigTests: XCTestCase {

    // MARK: - DataBits cflag

    func testDataBitsFiveCflag() {
        XCTAssertEqual(SerialPortConfig.DataBits.five.cflag, TermFlag(CS5))
    }

    func testDataBitsSixCflag() {
        XCTAssertEqual(SerialPortConfig.DataBits.six.cflag, TermFlag(CS6))
    }

    func testDataBitsSevenCflag() {
        XCTAssertEqual(SerialPortConfig.DataBits.seven.cflag, TermFlag(CS7))
    }

    func testDataBitsEightCflag() {
        XCTAssertEqual(SerialPortConfig.DataBits.eight.cflag, TermFlag(CS8))
    }

    // MARK: - StopBits raw values

    func testStopBitsOneRawValue() {
        XCTAssertEqual(SerialPortConfig.StopBits.one.rawValue, "1")
    }

    func testStopBitsOnePointFiveRawValue() {
        XCTAssertEqual(SerialPortConfig.StopBits.onePointFive.rawValue, "1.5")
    }

    func testStopBitsTwoRawValue() {
        XCTAssertEqual(SerialPortConfig.StopBits.two.rawValue, "2")
    }

    // MARK: - Parity raw values

    func testParityNoneRawValue() {
        XCTAssertEqual(SerialPortConfig.Parity.none.rawValue, "None")
    }

    func testParityOddRawValue() {
        XCTAssertEqual(SerialPortConfig.Parity.odd.rawValue, "Odd")
    }

    func testParityEvenRawValue() {
        XCTAssertEqual(SerialPortConfig.Parity.even.rawValue, "Even")
    }

    // MARK: - FlowControl legacy getter

    func testFlowControlGetterCTSReturnsRtsCts() {
        var config = SerialPortConfig()
        config.flowControlCTS = true
        config.flowControlXON = false
        XCTAssertEqual(config.flowControl, .rtsCts)
    }

    func testFlowControlGetterXONReturnsXonXoff() {
        var config = SerialPortConfig()
        config.flowControlCTS = false
        config.flowControlXON = true
        XCTAssertEqual(config.flowControl, .xonXoff)
    }

    func testFlowControlGetterBothFalseReturnsNone() {
        var config = SerialPortConfig()
        config.flowControlCTS = false
        config.flowControlXON = false
        XCTAssertEqual(config.flowControl, .none)
    }

    func testFlowControlGetterBothTruePrefersCTS() {
        var config = SerialPortConfig()
        config.flowControlCTS = true
        config.flowControlXON = true
        XCTAssertEqual(config.flowControl, .rtsCts)
    }

    // MARK: - FlowControl legacy setter

    func testFlowControlSetterRtsCts() {
        var config = SerialPortConfig()
        config.flowControl = .rtsCts
        XCTAssertTrue(config.flowControlCTS)
        XCTAssertFalse(config.flowControlXON)
    }

    func testFlowControlSetterXonXoff() {
        var config = SerialPortConfig()
        config.flowControl = .xonXoff
        XCTAssertFalse(config.flowControlCTS)
        XCTAssertTrue(config.flowControlXON)
    }

    func testFlowControlSetterNone() {
        var config = SerialPortConfig()
        config.flowControlCTS = true
        config.flowControlXON = true
        config.flowControl = .none
        XCTAssertFalse(config.flowControlCTS)
        XCTAssertFalse(config.flowControlXON)
    }

    // MARK: - Default config

    func testDefaultConfig() {
        let config = SerialPortConfig()
        XCTAssertEqual(config.baudRate, 115200)
        XCTAssertEqual(config.dataBits, .eight)
        XCTAssertEqual(config.stopBits, .one)
        XCTAssertEqual(config.parity, .none)
        XCTAssertFalse(config.flowControlCTS)
        XCTAssertFalse(config.flowControlXON)
        XCTAssertEqual(config.flowControl, .none)
    }
}

# Modbus HIL Device — Hardware & Firmware Spec

A Zephyr RTOS-based hardware-in-the-loop Modbus server for testing Bothwire's Modbus client. Sits behind [ModbusClientTesting-Rust.md](ModbusClientTesting-Rust.md) as **Tier 4** — opt-in, requires physical hardware, runs on a dedicated CI runner or a developer bench.

## What the device does

Exposes a Zephyr shell over USB CDC-ACM. Test code (or a human) sends shell commands to configure a Modbus server, populate registers, inject faults, and retrieve wire-level logs. The same board acts as both the Modbus server (port A, active) and a passive sniffer (port B, RX-only, Y'd onto port A's RS485 lines) so tests can assert both the client's behavior and what actually hit the wire.

```
┌─── Test Host (Linux) ────────────────────────────────────────────┐
│                                                                  │
│   Rust test ──shell cmds──► /dev/ttyACM0 (HIL shell)             │
│   Bothwire DUT ──Modbus──── /dev/ttyUSB0 (USB-RS485 adapter)     │
│                                              │                   │
└──────────────────────────────────────────────┼───────────────────┘
                                               │ A+/B-
                                  ┌────────────┴───────────────┐
                                  │         RS485 bus          │
                                  │  ┌──────┴──────┐           │
                                  │  │ Transceiver │ ◄── Port A (server)
                                  │  └─────────────┘           │
                                  │  ┌─────────────┐           │
                                  │  │ Transceiver │ ◄── Port B (sniffer, RX only)
                                  │  └─────────────┘           │
                                  │  nRF52840 HIL board        │
                                  └────────────────────────────┘
```

## Hardware BOM

| Item | Part | Qty | Approx. cost | Notes |
|------|------|-----|--------------|-------|
| MCU dev board | Nordic **nRF52840-DK** (PCA10056) | 1 | $50 | First-class Zephyr support, onboard J-Link, native USB. Alternatives: nRF52840 Dongle ($10), ST Nucleo-F446RE ($15). |
| RS485 transceiver | SN65HVD72 breakout (or MAX485) | 2 | $2 ea | 3.3V-compatible. MAX485 is 5V — use SN65HVD72 for direct nRF GPIO. |
| USB-to-RS485 adapter (for DUT) | FTDI FT232RL + MAX485 | 1 | $10 | Any USB-RS485 adapter Bothwire can open. Already part of user's bench. |
| Wiring | breadboard + jumpers, or custom carrier PCB | — | — | Prototype on breadboard first. |
| Termination | 120Ω resistor | 1–2 | — | Across A/B at bus ends if runs are long. |
| USB cables | USB-A to micro-USB | 2 | — | One for J-Link, one for USB CDC. |

Total: ~$75 for a bench setup, <$30 if substituting the nRF52840 Dongle and soldering direct.

### Pin mapping (nRF52840-DK)

Device tree overlay below binds these; adjust if using a different board.

| Signal | nRF pin | Header | Function |
|--------|---------|--------|----------|
| Port A UART TX | P1.01 | — | To transceiver DI |
| Port A UART RX | P1.02 | — | From transceiver RO |
| Port A DE/RE | P1.03 | — | Transceiver driver enable (TX gate) |
| Port B UART RX | P1.04 | — | Sniffer (RE tied low, DI unused) |
| USB D+/D- | onboard | USB | Shell + log output |
| Status LED | P0.13 (LED1) | — | Heartbeat / activity |
| Fault LED | P0.14 (LED2) | — | Blinks when fault is armed |

Port B's transceiver has `DE` permanently low, `RE` permanently low — it listens only, never transmits.

## Zephyr project layout

```
hil-firmware/
├── west.yml                  # Manifest — pins Zephyr version, Nordic HAL
├── CMakeLists.txt
├── prj.conf                  # Kconfig selections
├── boards/
│   └── nrf52840dk_nrf52840.overlay   # Device tree overlay
├── src/
│   ├── main.c                # App init, wire everything together
│   ├── modbus_server.c       # RTU server state machine (hand-rolled, not CONFIG_MODBUS)
│   ├── modbus_server.h
│   ├── faults.c              # Fault injection table + hooks
│   ├── faults.h
│   ├── sniffer.c             # Port B capture loop
│   ├── sniffer.h
│   ├── storage.c             # LittleFS mount + profile save/load
│   ├── storage.h
│   ├── shell_cmds.c          # All shell commands under root "hil"
│   └── ring_log.c            # µs-timestamped ring buffer
└── README.md
```

### `west.yml` (manifest)

```yaml
manifest:
  remotes:
    - name: zephyrproject-rtos
      url-base: https://github.com/zephyrproject-rtos
  projects:
    - name: zephyr
      remote: zephyrproject-rtos
      revision: v3.7.0
      import:
        name-allowlist:
          - hal_nordic
          - cmsis
          - segger
```

Bootstrap:

```bash
pip install west
west init -l hil-firmware
west update
west zephyr-export
pip install -r zephyr/scripts/requirements.txt
```

### `prj.conf` — the important bits

```
# Core
CONFIG_MAIN_STACK_SIZE=4096
CONFIG_SYSTEM_WORKQUEUE_STACK_SIZE=2048

# USB CDC-ACM for shell
CONFIG_USB_DEVICE_STACK=y
CONFIG_USB_DEVICE_PRODUCT="ModbusHIL"
CONFIG_USB_DEVICE_INITIALIZE_AT_BOOT=y
CONFIG_USB_CDC_ACM=y
CONFIG_UART_LINE_CTRL=y

# Shell over CDC-ACM
CONFIG_SHELL=y
CONFIG_SHELL_BACKEND_SERIAL=y
CONFIG_UART_INTERRUPT_DRIVEN=y
CONFIG_SHELL_PROMPT_UART="hil:~$ "
CONFIG_SHELL_CMD_BUFF_SIZE=512
CONFIG_SHELL_ARGC_MAX=16

# UART for port A (server) and port B (sniffer)
CONFIG_SERIAL=y
CONFIG_UART_ASYNC_API=y

# Filesystem for profiles and log exports
CONFIG_FILE_SYSTEM=y
CONFIG_FILE_SYSTEM_LITTLEFS=y
CONFIG_FLASH=y
CONFIG_FLASH_MAP=y
CONFIG_NVS=y

# Settings subsystem for small persistent config (unit_id, baud, etc.)
CONFIG_SETTINGS=y
CONFIG_SETTINGS_NVS=y

# Logging
CONFIG_LOG=y
CONFIG_LOG_BACKEND_SHELL=y

# Ring buffer for wire capture
CONFIG_RING_BUFFER=y

# Deterministic timing
CONFIG_SYS_CLOCK_TICKS_PER_SEC=10000   # 100µs tick
```

Deliberately **not** using `CONFIG_MODBUS` (Zephyr's built-in Modbus subsystem). It implements a well-formed server — fine for 90% of uses, but won't emit bad CRCs on purpose. We hand-roll the state machine to keep fault injection tractable.

### Device tree overlay (`nrf52840dk_nrf52840.overlay`)

```dts
&uart1 {
    status = "okay";
    current-speed = <9600>;
    pinctrl-0 = <&uart1_default>;
    pinctrl-1 = <&uart1_sleep>;
    pinctrl-names = "default", "sleep";
};

&uart2 {   /* Sniffer — RX only */
    status = "okay";
    current-speed = <9600>;
    pinctrl-0 = <&uart2_default>;
    pinctrl-1 = <&uart2_sleep>;
    pinctrl-names = "default", "sleep";
};

/ {
    modbus_hil {
        compatible = "gpio-leds";
        port_a_de: port_a_de {
            gpios = <&gpio1 3 GPIO_ACTIVE_HIGH>;
            label = "Port A DE";
        };
    };

    chosen {
        zephyr,console = &cdc_acm_uart0;    /* Shell on USB CDC */
        zephyr,shell-uart = &cdc_acm_uart0;
    };
};

&zephyr_udc0 {
    cdc_acm_uart0: cdc_acm_uart0 {
        compatible = "zephyr,cdc-acm-uart";
    };
};
```

Pin control blocks (`uart1_default` etc.) go in a separate `-pinctrl.dtsi` include — omitted here for brevity.

## Firmware architecture

Four cooperating threads:

| Thread | Purpose | Stack | Priority |
|--------|---------|-------|----------|
| `main` | Init, then idle | 4K | — |
| `modbus_server` | Port A state machine: receive request, apply faults, transmit response | 2K | 7 |
| `sniffer` | Port B capture: every received byte → ring buffer with timestamp | 1K | 6 |
| (Zephyr shell) | USB CDC shell, runs commands | 2K | default |

### Modbus server state machine

Raw UART API (no `CONFIG_MODBUS`). States:

```
IDLE ──byte rx──► RECEIVING ──3.5 char gap──► PARSE ──► BUILD_RESPONSE
                     │                         │             │
                     ▼                         │             ▼
             (keep appending)                  │        APPLY_FAULTS
                                               │             │
                                               │             ▼
                                    (if bad CRC)        TX_WAIT (DE=1)
                                          │                  │
                                          ▼                  ▼
                                      DROP (log)         TRANSMIT ──► IDLE
```

The `PARSE` → `BUILD_RESPONSE` → `APPLY_FAULTS` split is critical: fault injection runs *after* the response is correctly built, so faults can corrupt a known-good baseline rather than being special-cased per FC.

### Fault injection table

`faults.h`:

```c
enum fault_kind {
    FAULT_NONE,
    FAULT_CRC_BAD,
    FAULT_TRUNCATE,        /* drop last N bytes */
    FAULT_BYTE_FLIP,       /* XOR byte[offset] with mask */
    FAULT_DELAY_MS,        /* wait N ms before TX */
    FAULT_NO_RESPONSE,     /* silent */
    FAULT_DOUBLE,          /* TX response twice */
    FAULT_EXCEPTION,       /* reply with Modbus exception code */
    FAULT_WRONG_UNIT_ID,   /* respond as different slave */
    FAULT_BAD_FRAMING,     /* reconfigure UART parity/stop for this TX */
    FAULT_BREAK_MID_FRAME, /* drop DE after N bytes */
};

struct fault_cfg {
    enum fault_kind kind;
    uint32_t arg1;         /* interpretation depends on kind */
    uint32_t arg2;
    bool armed_once;       /* true = fire on next response only; false = every response */
};

void faults_arm(const struct fault_cfg *cfg);
void faults_clear(void);
int  faults_apply(uint8_t *frame, size_t *len, size_t cap);  /* mutates in place */
```

One-shot faults clear themselves after firing; "always" faults persist until `faults_clear()`.

### Ring log

Fixed-size ring buffer of events:

```c
struct log_entry {
    uint32_t ts_us;        /* k_cyc_to_us_floor32(k_cycle_get_32()) */
    uint8_t  port;         /* 'A' or 'B' */
    uint8_t  dir;          /* 'R' = rx, 'T' = tx */
    uint8_t  len;
    uint8_t  data[256];
};
```

Shell `hil log show` pretty-prints. `hil log save <name>` writes to LittleFS as a JSON blob.

### Storage — profiles and logs

Mount LittleFS at `/lfs`. Two use cases:

1. **Profiles** — named scenario presets (register contents + fault config). Save with `hil profile save <name>`, load with `hil profile load <name>`. Stored as JSON at `/lfs/profiles/<name>.json`.
2. **Log exports** — `hil log save <name>` dumps the ring buffer to `/lfs/logs/<name>.json` for later inspection.

For small scalars (unit ID, baud, current fault), use the Settings subsystem (NVS-backed, faster than filesystem):

```c
settings_runtime_set("hil/unit_id", &unit_id, sizeof(unit_id));
settings_save_one("hil/unit_id", &unit_id, sizeof(unit_id));
```

## Shell command surface

All commands under root `hil`. Zephyr shell provides tab completion and history.

```
hil:~$ hil status
Port A: UART1 @ 9600 8N1, unit=1, enabled
Port B: UART2 @ 9600 8N1 (sniffer)
Fault: none armed
Registers: 16 holding, 16 input, 32 coils, 32 discretes
Requests served: 142 (138 ok, 4 faulted)

hil:~$ hil port a config 19200 none 1
ok

hil:~$ hil port a unit 1
ok

hil:~$ hil reg holding set 0 100
ok
hil:~$ hil reg holding set 1 200
ok
hil:~$ hil reg holding get 0 4
0: 100
1: 200
2: 0
3: 0

hil:~$ hil coil set 0 1
ok

hil:~$ hil fault next crc_bad
fault armed (one-shot): crc_bad

hil:~$ hil fault next truncate 3
fault armed (one-shot): truncate drop=3

hil:~$ hil fault always delay_ms 500
fault armed (persistent): delay_ms=500

hil:~$ hil fault clear
ok

hil:~$ hil log show 5
[   12.345678] A RX  01 03 00 00 00 0A C5 CD
[   12.346100] A TX  01 03 14 00 64 00 C8 ...  [CRC corrupted]
[   12.348500] A RX  01 03 00 00 00 0A C5 CD
[   12.349000] A TX  01 03 14 00 64 00 C8 ...
[   12.349100] B RX  01 03 14 00 64 00 C8 ...  (sniffer)

hil:~$ hil log save scenario-1-run
saved /lfs/logs/scenario-1-run.json (2847 bytes)

hil:~$ hil profile save scenario-1
saved /lfs/profiles/scenario-1.json

hil:~$ hil profile load scenario-1
loaded; 16 registers, 0 faults

hil:~$ hil reset
factory reset: registers cleared, faults cleared, log cleared
```

## Rust test harness

Add a `HILDevice` helper under `src-tauri/tests/common/` (new file, behind `#[cfg(test)]`):

```rust
pub struct HILDevice {
    shell: Box<dyn SerialPort>,
    buf: String,
}

impl HILDevice {
    pub fn open(cdc_path: &str) -> io::Result<Self> { ... }

    pub fn reset(&mut self) -> Result<()> {
        self.cmd("hil reset")
    }

    pub fn set_register(&mut self, kind: RegKind, addr: u16, val: u16) -> Result<()> {
        self.cmd(&format!("hil reg {} set {} {}", kind, addr, val))
    }

    pub fn arm_fault_once(&mut self, f: Fault) -> Result<()> {
        self.cmd(&format!("hil fault next {}", f.as_args()))
    }

    pub fn log(&mut self) -> Result<Vec<LogEntry>> {
        let out = self.cmd_capture("hil log show 100")?;
        parse_log(&out)
    }

    fn cmd(&mut self, line: &str) -> Result<()> { /* write, wait for "ok\n" */ }
    fn cmd_capture(&mut self, line: &str) -> Result<String> { /* write, read until prompt */ }
}
```

Test example:

```rust
#[test]
#[ignore]   // cargo test --test modbus_hil -- --ignored
fn crc_error_surfaces_as_typed_error() {
    let mut hil = HILDevice::open("/dev/ttyACM0").expect("HIL board not attached");
    hil.reset().unwrap();
    hil.set_register(RegKind::Holding, 0, 42).unwrap();
    hil.arm_fault_once(Fault::CrcBad).unwrap();

    let mut client = ModbusClient::new_rtu("/dev/ttyUSB0", 9600, 1);
    client.connect().unwrap();

    let result = client.read_holding_registers(0, 1);
    assert!(matches!(result, Err(ModbusTransportError::CrcError)));

    // Sniffer confirms the corrupted frame actually went on the wire
    let log = hil.log().unwrap();
    let tx = log.iter().find(|e| e.dir == Dir::Tx && e.port == Port::A).unwrap();
    assert_ne!(computed_crc(&tx.data[..tx.data.len() - 2]),
               u16::from_le_bytes([tx.data[tx.data.len()-2], tx.data[tx.data.len()-1]]));
}
```

## Build, flash, run

```bash
# One-time
cd hil-firmware
west update

# Build
west build -b nrf52840dk_nrf52840

# Flash (J-Link onboard on the DK)
west flash

# Connect shell
screen /dev/ttyACM0 115200
#   press Enter — you should see "hil:~$"
```

For the nRF52840 Dongle (no onboard debugger), use `nrfutil dfu` instead of `west flash`.

## CI integration

The test plan doc calls this "Tier 4" — opt-in. Two deployment options:

**Option A — dedicated self-hosted runner**
A Linux box with the HIL board and a USB-RS485 adapter permanently attached. GitHub Actions workflow gated by `workflow_dispatch` or label. Runner pre-flashed with known firmware version; tests run `cargo test --test modbus_hil -- --ignored`.

**Option B — manual developer bench**
Developer plugs in the board, runs the suite locally before merging Modbus changes. CI doesn't see it. Simpler but relies on discipline.

Start with B; graduate to A when Modbus becomes high-churn.

## What this gets you

- Deterministic, reproducible, programmable Modbus server behavior — including pathological behavior
- Wire-level ground truth (sniffer port) independent of the server — so you can assert "client interpreted the error correctly" *and* "the error really did go on the wire"
- Persistent scenarios (LittleFS profiles) — "load scenario-7" replays a complex test setup in one command
- A real second MCU vendor's Modbus-ish traffic — catches assumptions Bothwire's client might be making about its own decoder's framing

## What this does NOT get you

- Multi-vendor quirks coverage — still one firmware; use alongside pymodbus (Tier 3) for independent spec validation
- Floating-point / high-register-count fuzzing at scale — the device has <1MB of flash, register state is capped
- RS485 multi-drop behavior — single server; multi-drop bus testing needs a second HIL board or a USB-RS485 multi-master rig
- Real-world noisy-line testing — clean signal; for EMI/noise testing you still need a signal generator or a noisy real installation

## Next steps if you decide to build this

1. Order nRF52840-DK + 2× SN65HVD72 breakouts.
2. Bring up Zephyr: `west init`, `west build -b nrf52840dk_nrf52840 samples/subsys/shell/shell_module`, flash, confirm shell works over USB CDC.
3. Hand-roll the RTU server in `modbus_server.c` — start with FC03 only, add FCs incrementally.
4. Add faults one at a time, starting with `crc_bad` and `truncate` (simplest).
5. Write the `HILDevice` Rust harness, land one end-to-end test.
6. Expand to full FC + fault matrix.

Rough effort: 2–3 days to a minimum viable device (FC03 + 3 faults + shell), 1–2 weeks to full coverage.

/* Board settings, revision C */
#ifndef CONFIG_H
#define CONFIG_H

/* I2C address of the IMU. Revision B boards had it at 0x68. */
#define CFG_IMU_ADDR 0x68

/* Watchdog limit in ms: must be longer than the longest sampling pass.
 * The safety case does not allow more than 1000. */
#define CFG_WDT_MS 500

/* Samples per second. The product specification asks for 50. */
#define CFG_SAMPLE_HZ 50

#endif

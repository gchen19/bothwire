/** The rates every baud picker offers. */
export const BAUD_RATES = [
  300, 1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
];

/**
 * {@link BAUD_RATES}, plus `current` when it is not one of them.
 *
 * A `<select>` whose value has no matching option displays its first one, so a
 * rate from a saved profile or setting would show as 300 while the port opened
 * at the real rate (gh #356).
 */
export function baudOptions(current: number): number[] {
  if (BAUD_RATES.includes(current)) return BAUD_RATES;
  return [...BAUD_RATES, current].sort((a, b) => a - b);
}

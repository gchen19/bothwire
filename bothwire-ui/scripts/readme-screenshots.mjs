#!/usr/bin/env node
// Takes the README's screenshots, docs/images/bothwire-{dark,light}.png, from the
// browser dev mode. The device is made up: a modem answering AT commands. The two
// functions below repeat the rules of the real hex store and AT decoder; keep them in
// step, so that the pictures show nothing the app does not do.
//
//   npx playwright install --only-shell chromium   # once
//   node scripts/readme-screenshots.mjs

/* global window -- the functions given to `page` run in the browser */

import { fileURLToPath } from 'node:url';
import { chromium } from '@playwright/test';
import { createServer } from 'vite';

const root = fileURLToPath(new URL('..', import.meta.url));

/** What the terminal showed, piece by piece: [direction, text]. A modem echoes. */
const TRAFFIC = [
  ['TX', 'AT\r\n'],
  ['RX', 'AT\r\nOK\r\n'],
  ['TX', 'AT+CGMR\r\n'],
  ['RX', 'AT+CGMR\r\nmodem-fw 2.4.1\r\nOK\r\n'],
  ['TX', 'AT+CSQ\r\n'],
  ['RX', 'AT+CSQ\r\n+CSQ: 24,99\r\nOK\r\n'],
  ['TX', 'AT+CREG?\r\n'],
  ['RX', 'AT+CREG?\r\n+CREG: 0,1\r\nOK\r\n'],
  ['TX', 'AT+CPIN?\r\n'],
  ['RX', 'AT+CPIN?\r\n+CME ERROR: 10\r\n'],
  ['RX', '+CREG: 1,5\r\n'],
  ['TX', 'AT+COPS?\r\n'],
  ['RX', 'AT+COPS?\r\n+COPS: 0,0,"Example Mobile",7\r\nOK\r\n'],
];

/** Sixteen bytes to a line, formatted as in src-tauri/src/hex_store.rs. */
function hexDump(start) {
  const offsets = { TX: 0, RX: 0 };
  const entries = TRAFFIC.flatMap(([direction, text], i) => {
    const bytes = [...Buffer.from(text, 'latin1')];
    const lines = [];
    for (let at = 0; at < bytes.length; at += 16) {
      const row = bytes.slice(at, at + 16);
      const cells = Array.from({ length: 16 }, (_, n) =>
        n < row.length ? row[n].toString(16).padStart(2, '0').toUpperCase() : '  '
      );
      cells.splice(8, 0, '');
      const ascii = row.map((b) => (b >= 0x20 && b <= 0x7e ? String.fromCharCode(b) : '.')).join('');
      lines.push({
        direction,
        offset: offsets[direction],
        hex: cells.join(' '),
        ascii: `|${ascii.padEnd(16)}|`,
        timestamp: start + i * 0.42,
      });
      offsets[direction] += row.length;
    }
    return lines;
  });
  return { entries, total_entries: entries.length, rx_bytes: offsets.RX, tx_bytes: offsets.TX };
}

/**
 * One message to a line, classified as in src-tauri/src/decoders/at.rs. Only received
 * data: a session does not pass what it sends to its decoders (src-tauri/src/lib.rs).
 */
function decoded(start) {
  return TRAFFIC.flatMap(([direction, text], i) =>
    (direction === 'RX' ? text : '')
      .split('\r\n')
      .filter(Boolean)
      .map((raw) => {
        const [summary, color] =
          raw === 'OK'
            ? ['OK', 'green']
            : raw.startsWith('+CME ERROR:')
              ? [`Error: ${raw}`, 'red']
              : raw.startsWith('+')
                ? [`URC: ${raw}`, 'yellow']
                : raw.startsWith('AT')
                  ? [`Command: ${raw}`, 'cyan']
                  : [raw, 'gray'];
        const fields = [];
        if (color === 'yellow') {
          const [command, params] = raw.split(/:(.*)/s);
          fields.push({ name: 'Command', value: command });
          params.split(',').forEach((p, n) => fields.push({ name: `Param ${n + 1}`, value: p.trim() }));
        }
        return {
          decoder_name: 'AT Commands',
          summary,
          raw,
          fields,
          direction,
          timestamp: Math.round((start + i * 0.42) * 1000),
          color,
        };
      })
  );
}

const start = new Date('2026-01-15T10:24:07').getTime() / 1000;
const hex = hexDump(start);
const id = 'mock-serial-1';
const server = await createServer({ root, server: { port: 0, strictPort: false }, logLevel: 'error' });
await server.listen();
const url = server.resolvedUrls.local[0];
const browser = await chromium.launch();
try {
  for (const mode of ['dark', 'light']) {
    const page = await browser.newPage({
      viewport: { width: 1720, height: 720 },
      deviceScaleFactor: 1.5,
    });
    await page.addInitScript(
      ({ mode, hex, messages, id }) => {
        const quiet = { hex_dump: { ...hex, entries: [] }, decoder_messages: [] };
        const once = { hex_dump: hex, decoder_messages: messages };
        const responses = {
          decoder_list: [{ id: 'at-commands', name: 'AT Commands', enabled: true }],
        };
        // The panes poll and add what they get, so answer with the data one time,
        // and only after the page has settled.
        for (const cmd of Object.keys(once)) {
          Object.defineProperty(responses, cmd, {
            enumerable: true,
            get() {
              if (!window.__SHOT_READY__ || !once[cmd]) return quiet[cmd];
              const answer = once[cmd];
              once[cmd] = null;
              return answer;
            },
          });
        }
        window.__BOTHWIRE_MOCK_SEED__ = {
          settings: { mode, show_hex: true, show_decoder: true, sidebar_width: 190, terminal_pane_width: 330 },
          sessions: [
            { id, sessionType: 'serial', name: '/dev/ttyUSB0', port: '/dev/ttyUSB0', baud: 115200, connected: true, clientCount: 1 },
          ],
          responses,
        };
      },
      { mode, hex, messages: decoded(start), id }
    );
    await page.goto(`${url}?fixture=serial`);
    await page.locator('.xterm-screen').first().waitFor();
    await page.waitForTimeout(1500);
    const text = TRAFFIC.filter(([d]) => d === 'RX').map(([, t]) => t).join('');
    await page.evaluate(
      ({ data, id, hex }) => {
        window.__SHOT_READY__ = true;
        window.bothwireMock.rx(data);
        window.bothwireMock.emit('session-status', {
          sessionId: id,
          connected: true,
          bytes_sent: hex.tx_bytes,
          bytes_received: hex.rx_bytes,
        });
      },
      { data: text, id, hex }
    );
    await page.waitForTimeout(1500);
    await page.screenshot({ path: `${root}../docs/images/bothwire-${mode}.png` });
    await page.close();
  }
} finally {
  await browser.close();
  await server.close();
}

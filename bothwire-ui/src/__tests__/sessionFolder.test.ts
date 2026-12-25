import { describe, it, expect } from "vitest";
import { parseOsc7, sessionLabel, shortFolder } from "../utils/sessionFolder";
import type { SessionInfo } from "../components/Sidebar";

describe("parseOsc7 (gh #445)", () => {
  it.each([
    ["file://desk/home/ann/src", "desk", "/home/ann/src"],
    ["file:///tmp", "", "/tmp"],
    ["file://desk/", "desk", "/"],
    ["file://desk/a%20b/%C3%A9%25", "desk", "/a b/é%"],
    // Not every prompt encodes what it sends.
    ["file://desk/a b/c#1?", "desk", "/a b/c#1?"],
    ["file:///C:/Users/x", "", "C:\\Users\\x"],
    ["file://PC/C:/Program%20Files", "PC", "C:\\Program Files"],
    ["file:///C:\\Users\\x", "", "C:\\Users\\x"],
    ["file:///C:", "", "C:\\"],
    ["file:///C:x/y", "", "/C:x/y"],
  ])("reads %s", (data, host, path) => {
    expect(parseOsc7(data)).toEqual({ host, path });
  });

  it.each([
    "",
    "/tmp",
    "file://desk",
    "file:/tmp",
    "http://desk/tmp",
    "file://desk/%",
    "file://desk/%ff",
    "file://%zz/tmp",
    `file:///${"a".repeat(20000)}`,
  ])("ignores %.30s", (data) => {
    expect(parseOsc7(data)).toBeNull();
  });
});

describe("shortFolder (gh #445)", () => {
  it.each([
    ["~", "~"],
    ["/", "/"],
    ["~/projects/firmware", "~/projects/firmware"],
    ["~/projects/firmware/src", "…/firmware/src"],
    ["/opt/work/firmware/src/", "…/firmware/src/"],
    ["/a-folder-with-a-very-long-name", "/a-folder-with-a-very-long-name"],
    ["~/x/a-folder-with-a-very-long-name", "…/a-folder-with-a-very-long-name"],
    ["C:\\Users\\ann\\the-firmware\\src", "…\\the-firmware\\src"],
    ["~\\projects\\firmware\\src", "…\\firmware\\src"],
    ["/work/one\\two/three/four", "…/three/four"],
  ])("%s becomes %s", (folder, short) => {
    expect(shortFolder(folder, 135)).toBe(short);
  });

  it("shows more where there is room", () => {
    expect(shortFolder("~/projects/firmware/src", 161)).toBe("~/projects/firmware/src");
    expect(shortFolder("~/projects/firmware/src", 84)).toBe("…/src");
  });
});

describe("sessionLabel (gh #445)", () => {
  const session = (over: Partial<SessionInfo>): SessionInfo => ({
    id: "s",
    sessionType: "shell",
    portName: "Local Shell",
    baudRate: 0,
    connected: true,
    ...over,
  });
  const folder = { path: "/home/ann/projects/firmware/src", label: "~/projects/firmware/src" };

  it("names a shell after its folder", () => {
    expect(sessionLabel(session({ folder }))).toEqual({
      name: "",
      folder: "…/firmware/src",
      text: "…/firmware/src",
      full: "Local Shell — /home/ann/projects/firmware/src",
    });
  });

  it("keeps the name as it was while no folder is known", () => {
    expect(sessionLabel(session({}))).toMatchObject({ name: "Local Shell", folder: "" });
  });

  it("lets the user's name win", () => {
    expect(sessionLabel(session({ folder, customName: "Build" }))).toEqual({
      name: "Build",
      folder: "",
      text: "Build",
      full: "Build — /home/ann/projects/firmware/src",
    });
  });

  it("says which host an SSH session is on", () => {
    const ssh = session({
      sessionType: "ssh",
      portName: "ann@10.0.0.5",
      folder: { path: "/srv/www", label: "/srv/www", host: "web" },
    });
    expect(sessionLabel(ssh)).toEqual({
      name: "ann@10.0.0.5",
      folder: "/srv/www",
      text: "ann@10.0.0.5 /srv/www",
      full: "ann@10.0.0.5 — web:/srv/www",
    });
  });

  it("says which host an ssh in a shell went to", () => {
    const far = { path: "/srv/www", label: "/srv/www", host: "web" };
    expect(sessionLabel(session({ folder: far })).text).toBe("web /srv/www");
  });
});

import type { Happened, System } from "./types";

type Tauri = {
  core: { invoke: <T>(name: string, args?: object) => Promise<T> };
  event: { listen: (name: string, hear: (e: { payload: Happened }) => void) => Promise<() => void> };
};
const tauri = (window as unknown as { __TAURI__: Tauri }).__TAURI__;

/** Asks the service. What goes wrong comes back as a text for people. */
export const ask = <T = null>(what: string, args: object = {}) => tauri.core.invoke<T>("ask", { what, args });
export const choose = (what: "files" | "folder") => tauri.core.invoke<string[]>("choose", { what });
export const clipboard = () => tauri.core.invoke<{ files: string[]; cut: boolean }>("clipboard");
export const system = () => tauri.core.invoke<System>("system");
export const setSystem = (name: "autostart" | "menu", on: boolean) => tauri.core.invoke<System>("set_system", { name, on });
export const firstPage = () => tauri.core.invoke<string | null>("first_page");
export const quickClose = () => tauri.core.invoke<null>("quick_close");
export const openFolder = (path: string) => tauri.core.invoke<null>("open_folder", { path });
/** The page of Windows on which the user says which programs others may reach. */
export const openFirewall = () => tauri.core.invoke<null>("open_firewall");
/** Opens its folder in Explorer, with the file chosen in it. */
export const showFile = (path: string) => tauri.core.invoke<null>("show_file", { path });
/** Opens a copy from a vault in the program that belongs to it. Nothing else can be opened with this. */
export const openCopy = (path: string) => tauri.core.invoke<null>("open_copy", { path });
/** Where a file of an open vault can be looked at. It comes straight out of the service and is never written down. */
export const inVault = (id: string, path: string) => `http://vault.localhost/${id}/${path.split("/").map(encodeURIComponent).join("/")}`;
export const hear = (what: (e: Happened) => void) => tauri.event.listen("kaeru", (e) => what(e.payload));

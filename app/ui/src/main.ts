/// <reference types="vite/client" />
import { mount } from "svelte";
import App from "./App.svelte";
import Files from "./Files.svelte";
import Toolbar from "./Toolbar.svelte";
import "./app.css";

// Other windows are the same page with a query: the phone toolbar (docked to the screen view)
// with ?toolbar=<serial>, a phone's Files window with ?files=<serial>&name=<phone name>.
const query = new URLSearchParams(location.search);
const toolbar = query.get("toolbar");
const files = query.get("files");
const target = document.getElementById("app")!;
// No browser menu (Back, Refresh, Print, Inspect…) on right-click: this is an app, not a page.
// Text fields keep theirs, for Cut / Copy / Paste. Dev builds: Shift+right-click still inspects.
document.addEventListener("contextmenu", (e) => {
  const t = e.target as HTMLElement;
  const editable = t.closest("input, textarea, [contenteditable='true']");
  if (!editable && !(import.meta.env.DEV && e.shiftKey)) e.preventDefault();
});
// Only the toolbar window hides scrollbars; the main window must keep scrolling.
if (toolbar) document.body.classList.add("toolbar");
if (files) document.body.classList.add("files");
export default toolbar
  ? mount(Toolbar, { target, props: { serial: toolbar } })
  : files
    ? mount(Files, { target, props: { serial: files, name: query.get("name") ?? "Android phone" } })
    : mount(App, { target });

import { mount } from "svelte";
import App from "./App.svelte";
import Toolbar from "./Toolbar.svelte";
import "./app.css";

// The phone toolbar (docked to the screen view) is the same page with ?toolbar=<serial>.
const serial = new URLSearchParams(location.search).get("toolbar");
const target = document.getElementById("app")!;
// Only the toolbar window hides scrollbars; the main window must keep scrolling.
if (serial) document.body.classList.add("toolbar");
export default serial ? mount(Toolbar, { target, props: { serial } }) : mount(App, { target });

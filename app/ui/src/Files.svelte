<script lang="ts">
  import { onMount } from "svelte";
  import { getCurrentWebview } from "@tauri-apps/api/webview";
  import * as api from "./api";
  import type { PhoneEntry } from "./api";

  let { serial, name }: { serial: string; name: string } = $props();

  let dir = $state("/sdcard");
  let home = "/sdcard";
  let pathInput = $state("/sdcard");
  let entries = $state<PhoneEntry[]>([]);
  let selected = $state<Set<string>>(new Set());
  let anchor = $state<string | null>(null); // for shift-click ranges
  let showHidden = $state(false);
  let loading = $state(false);
  /** A long job (transfer, delete…): its label, and the progress the backend reports. */
  let busy = $state<string | null>(null);
  let progress = $state<api.FilesProgress | null>(null);
  let samples = $state<{ t: number; bytes: number }[]>([]);
  const percent = $derived(
    progress && progress.total_bytes > 0 ? Math.min(100, (100 * progress.bytes) / progress.total_bytes) : null,
  );
  const speed = $derived.by(() => {
    if (samples.length < 2) return null;
    const a = samples[0];
    const b = samples[samples.length - 1];
    const secs = (b.t - a.t) / 1000;
    return secs > 0.5 ? (b.bytes - a.bytes) / secs : null;
  });
  let notice = $state<{ text: string; error: boolean; reveal?: string } | null>(null);
  /** Phone files cut or copied in this window, waiting for "Paste here". */
  let clipboard = $state<{ paths: string[]; cut: boolean } | null>(null);
  /** An inline prompt: confirm a delete, or type a name. */
  let ask = $state<
    | { kind: "delete" }
    | { kind: "rename"; path: string; value: string }
    | { kind: "mkdir"; value: string }
    | null
  >(null);
  let dropping = $state(false);

  const visible = $derived(entries.filter((e) => showHidden || !e.name.startsWith(".")));
  const selection = $derived(visible.filter((e) => selected.has(e.name)));
  const paths = $derived(selection.map((e) => join(dir, e.name)));
  const crumbs = $derived(crumbsOf(dir));

  function join(d: string, n: string) {
    return d === "/" ? `/${n}` : `${d.replace(/\/+$/, "")}/${n}`;
  }
  function parentOf(d: string) {
    const t = d.replace(/\/+$/, "");
    const i = t.lastIndexOf("/");
    return i <= 0 ? "/" : t.slice(0, i);
  }
  function crumbsOf(d: string) {
    const parts = d.split("/").filter(Boolean);
    return [{ label: "/", path: "/" }].concat(
      parts.map((p, i) => ({ label: p, path: "/" + parts.slice(0, i + 1).join("/") })),
    );
  }
  function size(n: number) {
    if (n < 1024) return `${n} B`;
    const units = ["KB", "MB", "GB", "TB"];
    let v = n / 1024;
    let u = 0;
    while (v >= 1024 && u < units.length - 1) {
      v /= 1024;
      u++;
    }
    return `${v < 10 ? v.toFixed(1) : Math.round(v)} ${units[u]}`;
  }
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;

  async function open(d: string, keepSelection = false) {
    loading = true;
    try {
      const list = await api.filesList(serial, d);
      entries = list;
      if (d !== dir || !keepSelection) {
        selected = new Set();
        anchor = null;
      } else {
        selected = new Set([...selected].filter((n) => list.some((e) => e.name === n)));
      }
      dir = d;
      pathInput = d;
      if (notice?.error) notice = null;
    } catch (e) {
      notice = { text: String(e), error: true };
      pathInput = dir;
    } finally {
      loading = false;
    }
  }
  const refresh = () => open(dir, true);

  /** Runs a job that changes files, then refreshes the folder. */
  async function run(label: string, f: () => Promise<string | { text: string; reveal: string } | null>) {
    busy = label;
    progress = null;
    samples = [];
    notice = null;
    try {
      const done = await f();
      if (typeof done === "string") notice = { text: done, error: false };
      else if (done) notice = { ...done, error: false };
    } catch (e) {
      notice = { text: String(e), error: true };
    } finally {
      busy = null;
      progress = null;
      samples = [];
      ask = null;
      await refresh();
    }
  }

  function click(e: MouseEvent, entry: PhoneEntry) {
    const next = new Set(e.ctrlKey || e.metaKey ? selected : []);
    if (e.shiftKey && anchor) {
      const a = visible.findIndex((x) => x.name === anchor);
      const b = visible.findIndex((x) => x.name === entry.name);
      const [from, to] = a < b ? [a, b] : [b, a];
      for (const x of visible.slice(from, to + 1)) next.add(x.name);
    } else if ((e.ctrlKey || e.metaKey) && selected.has(entry.name)) {
      next.delete(entry.name);
    } else {
      next.add(entry.name);
      anchor = entry.name;
    }
    selected = next;
  }

  function activate(entry: PhoneEntry) {
    if (entry.kind === "dir") open(join(dir, entry.name));
    else if (entry.kind === "file") download(false, [join(dir, entry.name)]);
  }

  function download(cut: boolean, which = paths) {
    const n = which.length;
    run(cut ? "Moving to the PC" : "Copying to the PC", async () => {
      const saved = await api.filesDownload(serial, which, cut);
      if (saved.length === 0) return null; // cancelled
      return { text: `${cut ? "Moved" : "Copied"} ${plural(n, "item")} to the PC.`, reveal: saved[0] };
    });
  }

  function upload(dropped: string[] | null, folder = false) {
    run("Copying to the phone", async () => {
      const n = await api.filesUpload(serial, dir, dropped, folder);
      return n ? `Copied ${plural(n, "item")} to ${dir}.` : null;
    });
  }

  function paste() {
    if (!clipboard) return;
    const { paths: from, cut } = clipboard;
    run(cut ? "Moving" : "Copying", async () => {
      await api.filesPaste(serial, from, dir, cut);
      if (cut) clipboard = null;
      return `${cut ? "Moved" : "Copied"} ${plural(from.length, "item")} here.`;
    });
  }

  function remove() {
    const which = paths;
    run("Deleting", async () => {
      await api.filesDelete(serial, which);
      return `Deleted ${plural(which.length, "item")} from the phone.`;
    });
  }

  function submitName() {
    if (!ask || ask.kind === "delete") return;
    const value = ask.value.trim();
    if (!value) return;
    if (ask.kind === "rename") {
      const path = ask.path;
      run("Renaming", async () => {
        await api.filesRename(serial, path, value);
        selected = new Set([value]);
        return null;
      });
    } else {
      run("Creating the folder", async () => {
        await api.filesMkdir(serial, dir, value);
        selected = new Set([value]);
        return null;
      });
    }
  }

  function startRename() {
    if (selection.length !== 1) return;
    ask = { kind: "rename", path: paths[0], value: selection[0].name };
  }

  function keydown(e: KeyboardEvent) {
    if (busy || (e.target as HTMLElement).tagName === "INPUT") return;
    if (e.key === "Delete" && selection.length) ask = { kind: "delete" };
    else if (e.key === "F2") startRename();
    else if (e.key === "F5") refresh();
    else if (e.key === "Backspace" || (e.altKey && e.key === "ArrowUp")) open(parentOf(dir));
    else if (e.key === "Enter" && selection.length === 1) activate(selection[0]);
    else if (e.ctrlKey && e.key.toLowerCase() === "a") {
      e.preventDefault();
      selected = new Set(visible.map((x) => x.name));
    } else if (e.ctrlKey && e.key.toLowerCase() === "x" && paths.length) clipboard = { paths, cut: true };
    else if (e.ctrlKey && e.key.toLowerCase() === "c" && paths.length) clipboard = { paths, cut: false };
    else if (e.ctrlKey && e.key.toLowerCase() === "v") paste();
    else return;
    e.preventDefault();
  }

  onMount(() => {
    api.filesHome().then((h) => {
      home = h;
      open(h);
    });
    const offProgress = api.onFilesProgress((p) => {
      if (p.serial !== serial) return;
      progress = p;
      // Speed over the last few seconds.
      const now = performance.now();
      samples = [...samples.filter((x) => now - x.t < 4000), { t: now, bytes: p.bytes }];
    });
    // Files dragged in from Explorer are copied to the folder on show.
    const offDrop = getCurrentWebview().onDragDropEvent((e) => {
      const p = e.payload;
      if (p.type === "enter" || p.type === "over") dropping = !busy;
      else if (p.type === "leave") dropping = false;
      else if (p.type === "drop") {
        dropping = false;
        if (!busy && p.paths.length) upload(p.paths);
      }
    });
    return () => {
      offProgress.then((f) => f());
      offDrop.then((f) => f());
    };
  });
</script>

<svelte:window onkeydown={keydown} />

<div class="files" class:dropping>
  <header>
    <button title="Up one folder (Backspace)" aria-label="Up" disabled={dir === "/"} onclick={() => open(parentOf(dir))}>↑</button>
    <button title="Internal storage" aria-label="Home" onclick={() => open(home)}>⌂</button>
    <form class="path" onsubmit={(e) => { e.preventDefault(); open(pathInput.trim() || "/"); }}>
      <input bind:value={pathInput} spellcheck="false" aria-label="Folder on the phone" />
    </form>
    <button title="Refresh (F5)" aria-label="Refresh" onclick={refresh}>⟳</button>
  </header>

  <nav class="crumbs" aria-label="Folder path">
    {#each crumbs as c, i (c.path)}
      {#if i > 0}<span class="muted">›</span>{/if}
      <button class="link" onclick={() => open(c.path)}>{c.label === "/" ? name : c.label}</button>
    {/each}
  </nav>

  <div class="actions">
    <button disabled={!!busy} title="Copy files from the PC into this folder (or drag them here)" onclick={() => upload(null)}>⇪ Upload files</button>
    <button disabled={!!busy} title="Copy a folder from the PC into this folder" onclick={() => upload(null, true)}>Upload folder</button>
    <button disabled={!!busy} onclick={() => (ask = { kind: "mkdir", value: "New folder" })}>New folder</button>
    <span class="sep"></span>
    <button disabled={!!busy || !selection.length} title="Copy to a folder on the PC; the phone keeps them" onclick={() => download(false)}>⇩ Copy to PC</button>
    <button disabled={!!busy || !selection.length} title="Copy to a folder on the PC, then delete them from the phone" onclick={() => download(true)}>Move to PC</button>
    <span class="sep"></span>
    <button disabled={!!busy || !selection.length} title="Cut (Ctrl+X), then Paste in another phone folder" onclick={() => (clipboard = { paths, cut: true })}>Cut</button>
    <button disabled={!!busy || !selection.length} title="Copy on the phone (Ctrl+C), then Paste in another folder" onclick={() => (clipboard = { paths, cut: false })}>Copy</button>
    <button disabled={!!busy || !clipboard} title={clipboard ? `${clipboard.cut ? "Move" : "Copy"} ${plural(clipboard.paths.length, "item")} here (Ctrl+V)` : "Cut or copy something first"} onclick={paste}>
      Paste{clipboard ? ` (${clipboard.paths.length})` : ""}
    </button>
    <button disabled={!!busy || selection.length !== 1} title="Rename (F2)" onclick={startRename}>Rename</button>
    <button class="danger" disabled={!!busy || !selection.length} title="Delete from the phone (Del)" onclick={() => (ask = { kind: "delete" })}>Delete</button>
  </div>

  {#if ask?.kind === "delete"}
    <div class="ask danger-box">
      <span>Delete {selection.length === 1 ? `"${selection[0].name}"` : plural(selection.length, "item")} from the phone? This can't be undone.</span>
      <button class="danger-fill" onclick={remove}>Delete</button>
      <button onclick={() => (ask = null)}>Cancel</button>
    </div>
  {:else if ask}
    <form class="ask" onsubmit={(e) => { e.preventDefault(); submitName(); }}>
      <span>{ask.kind === "rename" ? "New name:" : "Folder name:"}</span>
      <!-- svelte-ignore a11y_autofocus -->
      <input bind:value={ask.value} autofocus spellcheck="false" onkeydown={(e) => e.key === "Escape" && (ask = null)} />
      <button class="primary" type="submit">{ask.kind === "rename" ? "Rename" : "Create"}</button>
      <button type="button" onclick={() => (ask = null)}>Cancel</button>
    </form>
  {/if}

  <div class="table" role="listbox" aria-multiselectable="true" aria-label="Files">
    <div class="row head">
      <span class="name">Name</span><span class="size">Size</span><span class="date">Modified</span>
    </div>
    {#each visible as e (e.name)}
      <div
        class="row"
        class:selected={selected.has(e.name)}
        class:cut={clipboard?.cut && clipboard.paths.includes(join(dir, e.name))}
        role="option"
        aria-selected={selected.has(e.name)}
        tabindex="-1"
        onclick={(ev) => click(ev, e)}
        ondblclick={() => activate(e)}
        onkeydown={() => {}}
      >
        <span class="name" title={e.name}>
          <span class="icon">{e.kind === "dir" ? "📁" : e.kind === "file" ? "📄" : "⚙"}</span>{e.name}
        </span>
        <span class="size">{e.kind === "file" ? size(e.size) : ""}</span>
        <span class="date">{e.modified}</span>
      </div>
    {:else}
      <p class="empty muted">{loading ? "Loading…" : "This folder is empty."}</p>
    {/each}
  </div>

  <footer>
    {#if busy}
      <span class="spinner"></span>
      <span class="grow">
        {busy}{progress && progress.total > 1 ? ` ${progress.done + 1} of ${progress.total}` : ""}{progress ? `: ${progress.name}` : "…"}
      </span>
      {#if progress && percent !== null}
        <span class="bar" role="progressbar" aria-valuenow={Math.round(percent)} aria-valuemin={0} aria-valuemax={100}>
          <span style:width="{percent}%"></span>
        </span>
        <span class="amount">
          {Math.floor(percent)}% · {size(progress.bytes)} of {size(progress.total_bytes)}{speed !== null ? ` · ${size(Math.max(0, speed))}/s` : ""}
        </span>
      {/if}
    {:else if notice}
      <span class="grow" class:error={notice.error}>{notice.text}</span>
      {#if notice.reveal}
        <button class="link" onclick={() => api.filesReveal(notice!.reveal!).catch(() => {})}>Show in folder</button>
      {/if}
    {:else}
      <span class="grow muted">
        {selection.length ? `${plural(selection.length, "item")} selected` : plural(visible.length, "item")}
        · drag files from the PC here to copy them to the phone
      </span>
    {/if}
    <label class="muted"><input type="checkbox" bind:checked={showHidden} /> Hidden files</label>
  </footer>

  {#if dropping}
    <div class="drop">Drop to copy into {dir}</div>
  {/if}
</div>

<style>
  .files { display: flex; flex-direction: column; height: 100vh; position: relative; }
  header, .actions, .ask, footer, .crumbs { display: flex; align-items: center; gap: 6px; padding: 6px 10px; }
  header { padding-top: 8px; }
  header button { width: 32px; padding: 4px 0; }
  .path { flex: 1; display: flex; }
  .path input, .ask input {
    flex: 1; font: inherit; padding: 5px 8px; border-radius: 6px;
    border: 1px solid var(--border); background: var(--card); color: var(--text); min-width: 0;
  }
  .crumbs { padding-top: 0; padding-bottom: 2px; flex-wrap: wrap; gap: 4px; font-size: 12px; }
  .actions { flex-wrap: wrap; border-bottom: 1px solid var(--border); }
  .actions button { padding: 4px 10px; font-size: 13px; }
  .sep { width: 1px; height: 20px; background: var(--border); margin: 0 2px; }
  button.link { border: none; background: none; padding: 0; color: var(--accent); font-size: 12px; }
  .danger { color: #dc2626; }
  .danger-box { background: #fee2e2; color: #7f1d1d; }
  .danger-box span { flex: 1; }
  .danger-fill { background: #dc2626; border-color: #dc2626; color: #fff; }
  .ask { border-bottom: 1px solid var(--border); }
  .table { flex: 1; overflow: auto; user-select: none; }
  .row {
    display: grid; grid-template-columns: 1fr 90px 140px; gap: 12px; align-items: center;
    padding: 4px 12px; cursor: default;
  }
  .row:not(.head):hover { background: color-mix(in srgb, var(--accent) 8%, transparent); }
  .row.selected { background: color-mix(in srgb, var(--accent) 22%, transparent); }
  .row.cut { opacity: 0.5; }
  .row.head {
    position: sticky; top: 0; background: var(--bg); font-size: 12px; color: var(--muted);
    border-bottom: 1px solid var(--border);
  }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .icon { margin-right: 6px; }
  .size, .date { font-size: 12px; color: var(--muted); font-variant-numeric: tabular-nums; }
  .size { text-align: right; }
  .empty { padding: 16px 12px; margin: 0; }
  .muted { color: var(--muted); }
  footer { border-top: 1px solid var(--border); font-size: 12px; min-height: 34px; }
  footer label { display: flex; align-items: center; gap: 4px; white-space: nowrap; }
  .grow { flex: 1; min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .error { color: #dc2626; }
  .bar {
    flex: none; width: 140px; height: 6px; border-radius: 3px; overflow: hidden;
    background: var(--border);
  }
  .bar span { display: block; height: 100%; background: var(--accent); transition: width 0.4s linear; }
  .amount { white-space: nowrap; font-variant-numeric: tabular-nums; color: var(--muted); }
  .spinner {
    width: 12px; height: 12px; border-radius: 50%; flex: none;
    border: 2px solid var(--border); border-top-color: var(--accent); animation: spin 0.8s linear infinite;
  }
  @keyframes spin { to { transform: rotate(360deg); } }
  .drop {
    position: absolute; inset: 8px; display: flex; align-items: center; justify-content: center;
    border: 2px dashed var(--accent); border-radius: 10px; font-size: 16px; pointer-events: none;
    background: color-mix(in srgb, var(--bg) 85%, transparent);
  }
</style>

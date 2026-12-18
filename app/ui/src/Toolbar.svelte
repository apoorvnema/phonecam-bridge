<script lang="ts">
  import { onMount } from "svelte";
  import * as api from "./api";

  let { serial }: { serial: string } = $props();
  let error = $state("");
  let recording = $state(false);
  let busy = $state<"shot" | "record" | null>(null);
  let saved = $state(false); // brief ✓ after a screenshot
  let options = $state<api.ViewOptions>({ screen_off: false, on_top: false });
  let switching = $state(false);

  async function toggle(key: keyof api.ViewOptions) {
    switching = true;
    error = "";
    try {
      await api.setScreenOptions(serial, { ...options, [key]: !options[key] });
    } catch (e) {
      error = String(e);
    } finally {
      switching = false;
    }
  }

  const buttons: { key: string; label: string; icon: string }[] = [
    { key: "power", label: "Power", icon: "⏻" },
    { key: "volume_up", label: "Volume up", icon: "🔊" },
    { key: "volume_down", label: "Volume down", icon: "🔉" },
    { key: "back", label: "Back", icon: "◀" },
    { key: "home", label: "Home", icon: "●" },
    { key: "recents", label: "Recent apps", icon: "■" },
    { key: "notifications", label: "Notifications", icon: "🔔" },
  ];

  async function press(key: string) {
    try {
      error = "";
      await api.pressButton(serial, key);
    } catch (e) {
      error = String(e);
    }
  }

  async function screenshot() {
    busy = "shot";
    error = "";
    try {
      await api.screenScreenshot(serial);
      saved = true;
      setTimeout(() => (saved = false), 1200);
    } catch (e) {
      error = String(e);
    } finally {
      busy = null;
    }
  }

  async function toggleRecording() {
    busy = "record";
    error = "";
    try {
      await api.setScreenRecording(serial, !recording);
    } catch (e) {
      error = String(e);
    } finally {
      busy = null;
    }
  }

  onMount(() => {
    api.screenRecording(serial).then((r) => (recording = r));
    api.screenOptions(serial).then((o) => o && (options = o));
    const off = [
      api.onScreenRecording((s, r) => {
        if (s === serial) recording = r;
      }),
      api.onScreenOptions((s, o) => {
        if (s === serial) options = o;
      }),
    ];
    return () => off.forEach((p) => p.then((f) => f()));
  });
</script>

<div class="bar" class:failed={error !== ""} title={error || undefined}>
  {#each buttons as b (b.key)}
    <button title={b.label} aria-label={b.label} onclick={() => press(b.key)}>{b.icon}</button>
  {/each}
  <span class="divider"></span>
  <button
    class="toggle"
    class:on={options.screen_off}
    title={options.screen_off
      ? "Turn the phone's own screen back on (the view reopens in place)"
      : "Turn the phone's own screen off while it's shown here (the view reopens in place)"}
    aria-label="Phone screen off"
    aria-pressed={options.screen_off}
    disabled={switching || busy !== null}
    onclick={() => toggle("screen_off")}
  >{switching ? "…" : "📴"}</button>
  <button
    class="toggle"
    class:on={options.on_top}
    title={options.on_top ? "Stop keeping the screen view on top" : "Keep the screen view on top of other windows"}
    aria-label="Always on top"
    aria-pressed={options.on_top}
    disabled={switching}
    onclick={() => toggle("on_top")}
  >📌</button>
  <span class="divider"></span>
  <button
    title="Take a screenshot"
    aria-label="Screenshot"
    disabled={busy !== null}
    onclick={screenshot}
  >{saved ? "✓" : busy === "shot" ? "…" : "📷"}</button>
  <button
    class="record"
    class:on={recording}
    title={recording
      ? "Stop recording and save the video"
      : "Record the screen (the view reopens in place, recording)"}
    aria-label={recording ? "Stop recording" : "Record the screen"}
    aria-pressed={recording}
    disabled={busy !== null}
    onclick={toggleRecording}
  >{busy === "record" ? "…" : recording ? "⏹" : "⏺"}</button>
  <button
    title="Open the folder of the last screenshot or recording"
    aria-label="Open captures folder"
    onclick={() => api.openCaptures().catch((e) => (error = String(e)))}
  >📁</button>
  <button
    title="Browse the phone's files: copy to and from the PC"
    aria-label="Phone files"
    onclick={() => api.openFiles(serial).catch((e) => (error = String(e)))}
  >🗂</button>
  <button class="close" title="Close the screen view" aria-label="Close" onclick={() => api.hideScreen(serial)}>✕</button>
</div>

<style>
  .bar {
    display: flex; flex-direction: column; align-items: center; gap: 3px; padding: 4px 0;
    width: 100vw; height: 100vh; box-sizing: border-box; background: #202124;
  }
  .bar.failed { box-shadow: inset 2px 0 0 #ef4444; }
  button {
    width: 32px; height: 32px; border: 0; border-radius: 6px; background: transparent;
    color: #e8eaed; font-size: 15px; cursor: pointer; padding: 0;
  }
  button:hover { background: #3c4043; }
  button:disabled { cursor: default; opacity: 0.7; }
  .divider { width: 22px; height: 1px; margin: 2px 0; background: #3c4043; flex: none; }
  .toggle.on { background: #3c4043; box-shadow: inset 0 0 0 1px #8ab4f8; }
  .record { color: #ef4444; }
  .record.on { background: #ef4444; color: #fff; animation: pulse 1.6s infinite; }
  .record.on:hover { background: #dc2626; }
  @keyframes pulse { 50% { opacity: 0.75; } }
  .close { margin-top: auto; font-size: 13px; }
</style>

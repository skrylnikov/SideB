import worklet from "./pcm.worklet.js?raw";

type Voice = {
  id: number;
  url: string;
  duration: number;
  at: number;
  started?: boolean;
  buffered?: number;
  complete?: boolean;
  playing?: boolean;
};
export class Transport extends EventTarget {
  private native = new Audio();
  private spare = document.createElement("audio");
  private worker?: Worker;
  private ctx?: AudioContext;
  private output?: GainNode;
  private active?: Voice;
  private next?: Voice;
  private node?: AudioWorkletNode;
  private setup?: Promise<void>;
  private serial = 0;
  private remote = false;
  private planned = "";
  private ending = false;
  private timer?: number;
  private url = "";
  private running = false;
  private level = 1;
  constructor() {
    super();
    for (const name of [
      "loadedmetadata",
      "playing",
      "pause",
      "timeupdate",
      "seeked",
      "ended",
      "error",
      "emptied",
    ]) {
      for (const element of [this.native, this.spare]) {
        element.addEventListener(name, () => {
          if (!this.active && element === this.native) this.emit(name);
        });
      }
    }
  }
  private emit(name: string) {
    this.dispatchEvent(new Event(name));
  }
  get src() {
    return this.url;
  }
  get paused() {
    return this.active ? !this.running : this.native.paused;
  }
  get seeking() {
    return !this.active && this.native.seeking;
  }
  get readyState() {
    return this.active ? (this.active.playing ? 4 : 0) : this.native.readyState;
  }
  get error() {
    return this.native.error;
  }
  get duration() {
    return this.active?.duration ?? this.native.duration;
  }
  get currentTime() {
    return this.active?.at ?? this.native.currentTime;
  }
  set currentTime(at: number) {
    const s = this.active;
    if (!s) {
      this.native.currentTime = at;
      return;
    }
    this.invalidate();
    const retained = s.complete ? Math.max(0, s.duration - 10) : s.at;
    if (!this.ending && at >= retained && at < (s.buffered ?? 0)) {
      s.at = at;
      this.node!.port.postMessage({ op: "seek", id: s.id, at: s.at });
      this.emit("seeked");
    } else if (at === 0) {
      const resume = this.running;
      this.load(this.url, 0, s.duration, this.remote);
      if (resume) void this.play();
    } else {
      this.useNative(at);
    }
  }
  set volume(level: number) {
    this.level = level;
    this.native.volume = level;
    this.native.muted = level === 0;
    if (this.output) this.output.gain.value = level;
  }
  warm(url: string, preload: "metadata" | "auto") {
    if (this.spare.getAttribute("src") === url) {
      if (preload === "auto") this.spare.preload = preload;
      return;
    }
    this.spare.preload = preload;
    this.spare.src = url;
  }
  cancelWarm(preload?: "auto" | "metadata") {
    if (
      !this.spare.hasAttribute("src") ||
      (preload && this.spare.preload !== preload)
    )
      return;
    this.spare.removeAttribute("src");
    this.spare.load();
  }
  private stream(remote: boolean, at: number) {
    // Keep the open range request and buffered bytes when the listener picks this track.
    if (
      !remote &&
      !this.spare.error &&
      this.spare.getAttribute("src") === this.url
    ) {
      [this.native, this.spare] = [this.spare, this.native];
      this.cancelWarm();
      this.volume = this.level;
      this.native.preload = "auto";
      if (at) this.native.currentTime = at;
      return;
    }
    this.cancelWarm();
    this.native.preload = remote ? "none" : "auto";
    this.native.src = this.url;
    if (at) this.native.currentTime = at;
  }
  load(url: string, at: number, duration?: number, remote = false) {
    const adopt =
      this.ending && !at && this.next?.url === url ? this.next : undefined;
    this.stop(this.active);
    this.url = url;
    this.remote = remote;
    this.planned = "";
    this.running = false;
    window.clearTimeout(this.timer);
    if (adopt) {
      this.next = undefined;
      this.active = adopt;
      this.emit("loadedmetadata");
      return adopt.at;
    }
    this.stop(this.next);
    this.next = undefined;
    this.node?.port.postMessage({ op: "reset" });
    if (this.ending) void this.ctx?.suspend();
    if (
      !at &&
      duration !== undefined &&
      window.isSecureContext &&
      window.AudioContext &&
      typeof AudioWorkletNode !== "undefined" &&
      window.Worker
    ) {
      this.active = { id: ++this.serial, url, duration, at: 0 };
      this.cancelWarm();
      if (this.native.hasAttribute("src")) {
        this.native.pause();
        this.native.removeAttribute("src");
        this.native.load();
      }
    } else {
      this.active = undefined;
      void this.ctx?.suspend();
      this.stream(remote, at);
    }
    return 0;
  }
  private useNative(at: number) {
    const resume = this.running;
    this.load(this.url, at, undefined, this.remote);
    if (resume)
      void this.native.play().catch((error) => {
        if (error.name === "NotAllowedError") this.emit("pause");
      });
  }
  private async init() {
    const ctx = (this.ctx ??= new AudioContext());
    this.output = ctx.createGain();
    this.output.gain.value = this.level;
    this.output.connect(ctx.destination);
    const url = URL.createObjectURL(
      new Blob([worklet], { type: "text/javascript" }),
    );
    try {
      await ctx.audioWorklet.addModule(url);
    } finally {
      URL.revokeObjectURL(url);
    }
    const node = (this.node = new AudioWorkletNode(ctx, "sideb-player", {
      numberOfInputs: 0,
      outputChannelCount: [2],
    }));
    node.connect(this.output);
    node.port.onmessage = ({ data }) => this.progress(data);
    node.onprocessorerror = () => {
      if (this.active) this.useNative(this.active.at);
      void ctx.close();
      this.ctx = this.setup = this.node = undefined;
    };
  }
  prepare() {
    if (
      this.worker ||
      !window.isSecureContext ||
      typeof AudioWorkletNode === "undefined" ||
      !window.Worker
    )
      return;
    try {
      const worker = (this.worker = new Worker(
        new URL("./decode.worker.ts", import.meta.url),
        { type: "module" },
      ));
      worker.onmessage = ({ data: id }) => {
        if (id === "ready") {
          // Opening the audio device can block the first click in Firefox.
          if (!this.ctx) {
            try {
              this.ctx = new AudioContext();
              void this.ctx.suspend();
            } catch {
              // Some browsers require a user gesture to open the context.
            }
          }
        } else if (this.active && this.active.id === id)
          this.useNative(this.active.at);
        else if (this.next?.id === id) this.cancelNext();
      };
      worker.onerror = () => {
        this.worker = undefined;
        worker.terminate();
        if (this.active?.started) this.useNative(this.active.at);
      };
    } catch {
      // The native player also works when workers are blocked.
    }
  }
  private stop(s?: Voice) {
    if (s?.started) this.worker?.postMessage({ id: s.id });
  }
  private async start(s: Voice, fade?: number) {
    this.prepare();
    if (!this.worker) throw Error("Worker unavailable");
    s.started = true;
    const { port1, port2 } = new MessageChannel();
    this.worker.postMessage(
      {
        id: s.id,
        url: new URL(s.url, location.href).href,
        rate: this.ctx!.sampleRate,
        port: port1,
      },
      [port1],
    );
    await this.setup;
    if (s !== this.active && s !== this.next) {
      port2.close();
      return;
    }
    this.node!.port.postMessage(
      { op: fade === undefined ? "load" : "next", id: s.id, port: port2, fade },
      [port2],
    );
  }
  private watch() {
    window.clearTimeout(this.timer);
    this.timer = window.setTimeout(() => {
      if (this.active && this.running) this.useNative(this.active.at);
    }, 20000);
  }
  private progress(data: {
    id: number;
    at: number;
    duration: number;
    buffered: number;
    ended: boolean;
    missed: boolean;
    overlap: number;
  }) {
    const s = this.active;
    if (!s || s.id !== data.id) return;
    if (data.missed) {
      this.useNative(s.at);
      return;
    }
    s.buffered = data.buffered;
    if (data.duration && !s.complete) {
      s.complete = true;
      s.duration = data.duration;
      this.emit("loadedmetadata");
    }
    if (!this.running && !data.ended) return;
    s.at = data.at;
    if (!s.playing) {
      s.playing = true;
      this.emit("playing");
    }
    this.watch();
    this.emit("timeupdate");
    if (data.ended) {
      if (this.next) this.next.at = data.overlap;
      this.ending = true;
      try {
        this.emit("ended");
      } finally {
        this.ending = false;
      }
    }
  }
  async play() {
    const s = this.active;
    if (!s) return this.native.play();
    this.running = true;
    this.watch();
    try {
      this.setup ??= this.init();
      await Promise.all([
        this.setup,
        this.ctx?.resume(),
        !s.started && this.start(s),
      ]);
    } catch {
      if (s === this.active) this.useNative(s.at);
    }
  }
  pause() {
    if (!this.active) {
      this.native.pause();
      return;
    }
    this.running = false;
    this.active.playing = false;
    window.clearTimeout(this.timer);
    void this.ctx?.suspend();
    this.emit("pause");
  }
  invalidate() {
    if (!this.ending) {
      this.planned = "";
      this.cancelNext();
    }
  }
  private cancelNext() {
    if (!this.next) return;
    this.stop(this.next);
    this.next = undefined;
    this.node?.port.postMessage({ op: "cancel" });
  }
  schedule(url: string, duration: number, fade: number) {
    if (!this.active || !this.node || this.planned === url || this.ending)
      return;
    this.cancelNext();
    this.planned = url;
    const next = (this.next = { id: ++this.serial, url, duration, at: 0 });
    void this.start(next, fade).catch(() => {
      if (this.next === next) this.cancelNext();
    });
  }
}

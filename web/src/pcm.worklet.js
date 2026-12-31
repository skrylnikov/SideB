// The decoder can only write as many frames as the output has released.
const capacity = sampleRate * 10;
const interval = Math.ceil(sampleRate / 8);

class Stream {
  constructor({ id, port }) {
    this.id = id;
    this.port = port;
    this.pcm = [new Float32Array(capacity), new Float32Array(capacity)];
    this.played = this.written = this.released = 0;
    this.eof = this.started = false;
    port.onmessage = ({ data }) => {
      if (!data) {
        this.eof = true;
        return;
      }
      const at = this.written % capacity;
      for (let c = 0; c < 2; c++) {
        const channel = data[c] || data[0];
        this.pcm[c].set(channel.subarray(0, capacity - at), at);
        if (at + channel.length > capacity)
          this.pcm[c].set(channel.subarray(capacity - at));
      }
      this.written += data[0].length;
    };
  }
  release() {
    if (!this.eof && this.played - this.released >= interval) {
      this.port.postMessage(this.played - this.released);
      this.released = this.played;
    }
  }
}

class Player extends AudioWorkletProcessor {
  constructor() {
    super();
    this.port.onmessage = ({ data }) => {
      if (data.op === "seek") {
        const s = this.current;
        if (s?.id === data.id) {
          const target = Math.round(data.at * sampleRate);
          // Credits may have freed this frame since the last position update.
          if (target < (s.eof ? s.written - capacity : s.released)) {
            this.port.postMessage({ id: s.id, missed: true });
            return;
          }
          s.played = target;
          s.release();
          s.started = false;
        }
        return;
      }
      this.next?.port.close();
      this.next = undefined;
      this.overlap = 0;
      if (data.op === "next") {
        this.next = new Stream(data);
        this.fade = Math.round(data.fade * sampleRate);
      } else if (data.op !== "cancel") {
        this.current?.port.close();
        this.current = data.port ? new Stream(data) : undefined;
      }
    };
  }
  process(_, [out]) {
    let i = 0;
    while (this.current && i < out[0].length) {
      const s = this.current,
        next = this.next;
      const left = s.written - s.played;
      if (!left && s.eof) {
        s.port.close();
        this.port.postMessage({
          id: s.id,
          at: s.played / sampleRate,
          ended: true,
          overlap: (next?.played || 0) / sampleRate,
        });
        this.current = next;
        this.next = undefined;
        this.overlap = 0;
        continue;
      }
      if (!s.eof && (!left || (!s.started && left < interval))) {
        s.started = false;
        break;
      }
      if (!s.started || s.played >= s.report || (s.eof && !s.reportedEnd)) {
        this.port.postMessage({
          id: s.id,
          at: s.played / sampleRate,
          buffered: s.written / sampleRate,
          duration: s.eof ? s.written / sampleRate : 0,
        });
        s.reportedEnd = s.eof;
        s.report = s.played + interval;
        s.started = true;
      }
      let n = Math.min(out[0].length - i, left);
      if (next && s.eof && this.fade && !this.overlap) {
        const fade = Math.min(
          this.fade,
          Math.floor(s.written / 2),
          next.eof ? Math.floor(next.written / 2) : next.written,
        );
        if (left <= fade) this.overlap = left;
        else n = Math.min(n, left - fade);
      }
      for (let j = 0; j < n; j++) {
        const at = s.played++ % capacity;
        if (this.overlap) {
          const mix = next.played / this.overlap;
          const b = next.played++ % capacity;
          for (let c = 0; c < 2; c++)
            out[c][i] = s.pcm[c][at] * (1 - mix) + next.pcm[c][b] * mix;
        } else {
          out[0][i] = s.pcm[0][at];
          out[1][i] = s.pcm[1][at];
        }
        i++;
      }
      s.release();
      if (this.overlap) next.release();
    }
    return true;
  }
}
registerProcessor("sideb-player", Player);

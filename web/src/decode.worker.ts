import { FLACDecoder } from "@wasm-audio-decoders/flac";
import { OggOpusDecoder } from "ogg-opus-decoder";
import { MPEGDecoder } from "mpg123-decoder";

function decoderFor(bytes: Uint8Array) {
  const magic = String.fromCharCode(...bytes.subarray(0, 4));
  if (magic === "fLaC") return new FLACDecoder();
  if (magic === "OggS") return new OggOpusDecoder();
  if (magic.startsWith("ID3") || (bytes[0] === 255 && (bytes[1] & 224) === 224))
    return new MPEGDecoder();
  throw Error("Unsupported stream");
}

// Keep the filter history and fractional position across packet boundaries.
function resampler(rate: number, output: number) {
  const radius = 24,
    phases = 512;
  const cutoff = Math.min(1, output / rate) * 0.95;
  const filters = Array.from({ length: phases }, (_, phase) => {
    const taps = new Float32Array(2 * radius);
    let sum = 0;
    for (let i = 0; i < taps.length; i++) {
      const t = i - radius + 1 - phase / phases;
      const x = Math.PI * t * cutoff;
      const w = (Math.PI * t) / radius;
      sum += taps[i] =
        (x ? Math.sin(x) / x : 1) *
        (0.42 + 0.5 * Math.cos(w) + 0.08 * Math.cos(2 * w));
    }
    return taps.map((v) => v / sum);
  });
  let inputFrames = 0,
    outputFrames = 0;
  let history: Float32Array[] = [];
  return (channels: Float32Array[], last: boolean) => {
    const count = channels[0]?.length ?? 0;
    const end = inputFrames + count;
    const until = last
      ? Math.round((end * output) / rate)
      : Math.ceil(((end - radius) * output) / rate);
    const result = (channels.length ? channels : history).map((_, c) => {
      const prev = history[c];
      const data = new Float32Array((prev?.length ?? 0) + count);
      if (prev) data.set(prev);
      if (count) data.set(channels[c], data.length - count);
      const start = end - data.length;
      const pcm = new Float32Array(Math.max(0, until - outputFrames));
      for (let i = 0; i < pcm.length; i++) {
        const pos = ((outputFrames + i) * rate) / output;
        const frame = Math.floor(pos);
        const taps = filters[Math.floor((pos - frame) * phases)];
        let value = 0;
        for (let j = 0; j < taps.length; j++) {
          const index = frame - start - radius + 1 + j;
          value +=
            taps[j] * data[Math.max(0, Math.min(data.length - 1, index))];
        }
        pcm[i] = value;
      }
      history[c] = data.slice(-2 * radius);
      return pcm;
    });
    inputFrames = end;
    outputFrames += result[0].length;
    return result;
  };
}

async function decode(
  url: string,
  port: MessagePort,
  rate: number,
  signal: AbortSignal,
) {
  let credit = 10 * rate;
  let wake: (() => void) | undefined;
  signal.onabort = () => wake?.();
  port.onmessage = ({ data }) => {
    credit += data;
    wake?.();
    wake = undefined;
  };
  const response = await fetch(url, { signal, headers: { Range: "bytes=0-" } });
  if (!response.ok || !response.body) throw Error("Audio unavailable");
  const reader = response.body.getReader();
  let head = new Uint8Array(0);
  while (head.length < 4) {
    const { value } = await reader.read();
    if (!value) throw Error("Empty stream");
    const prefix = new Uint8Array(head.length + value.length);
    prefix.set(head);
    prefix.set(value, head.length);
    head = prefix;
  }
  const decoder = decoderFor(head);
  await decoder.ready;
  try {
    // Constant FLAC frames may contain thousands of samples in a few bytes.
    const size = "decodeFrames" in decoder ? 1024 : 8192;
    let convert: ReturnType<typeof resampler> | undefined;
    let sourceRate = 0,
      channels = 0,
      frames = 0;
    let bytes: Uint8Array | undefined = head;
    let offset = 0;
    for (;;) {
      signal.throwIfAborted();
      if (bytes && offset >= bytes.length) {
        bytes = (await reader.read()).value;
        offset = 0;
      }
      const done = !bytes;
      const chunk = bytes
        ? await decoder.decode(bytes.subarray(offset, offset + size))
        : "flush" in decoder
          ? await decoder.flush()
          : null;
      offset += size;
      if (chunk?.errors.length) throw Error("Invalid audio");
      if (chunk?.samplesDecoded) {
        if (!sourceRate) {
          sourceRate = chunk.sampleRate;
          channels = chunk.channelData.length;
          if (!(
            sourceRate >= 8000 &&
            sourceRate <= 192000 &&
            channels >= 1 &&
            channels <= 2
          ))
            throw Error("Unsupported format");
          if (sourceRate !== rate) convert = resampler(sourceRate, rate);
        }
        if (
          sourceRate !== chunk.sampleRate ||
          channels !== chunk.channelData.length
        )
          throw Error("Format changed");
      } else if (!done) continue;
      const raw = chunk?.samplesDecoded ? chunk.channelData : [];
      const pcm = convert ? convert(raw, done) : raw;
      for (let i = 0; i < (pcm[0]?.length ?? 0);) {
        if (!credit)
          await new Promise<void>((resolve) => {
            wake = resolve;
          });
        signal.throwIfAborted();
        const n = Math.min(credit, pcm[0].length - i, 16384);
        const block = pcm.map((channel) => channel.slice(i, i + n));
        port.postMessage(
          block,
          block.map((channel) => channel.buffer),
        );
        frames += n;
        credit -= n;
        i += n;
      }
      if (done) {
        if (!frames) throw Error("No audio");
        port.postMessage(null);
        return;
      }
    }
  } finally {
    decoder.free();
  }
}

// Keep the compiled codecs across tracks. Each voice owns its HTTP request and PCM port.
const streams = new Map<number, AbortController>();
self.onmessage = async ({ data: { id, url, port, rate } }) => {
  if (!port) {
    streams.get(id)?.abort();
    return;
  }
  const controller = new AbortController();
  streams.set(id, controller);
  try {
    await decode(url, port, rate, controller.signal);
  } catch {
    if (!controller.signal.aborted) {
      controller.abort();
      self.postMessage(id);
    }
  } finally {
    streams.delete(id);
    // Let the worklet drain queued audio before closing its end of the port.
    port.onmessage = null;
  }
};

self.postMessage("ready");

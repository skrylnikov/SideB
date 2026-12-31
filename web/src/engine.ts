type Engine = {
  memory: WebAssembly.Memory;
  sb_input(size: number): number;
  sb_release(pointer: number, size: number): void;
  sb_rank(op: number, data: number, size: number): number;
  sb_rank_free(result: number): void;
};

export let engineModule: WebAssembly.Module;
let wasm: Engine;

export function installEngine(module: WebAssembly.Module) {
  engineModule = module;
  wasm = new WebAssembly.Instance(module).exports as Engine;
}

// Workers receive the compiled module with their first job.
const url = new URL("./engine.generated.wasm", import.meta.url);
if (typeof document !== "undefined") {
  try {
    const response = await fetch(url);
    if (!response.ok) throw Error("HTTP " + response.status);
    installEngine(
      response.headers.get("content-type") === "application/wasm"
        ? await WebAssembly.compileStreaming(response)
        : await WebAssembly.compile(await response.arrayBuffer()),
    );
  } catch (error) {
    document.getElementById("root")!.textContent =
      "Не удалось загрузить ядро рекомендаций. Обновите страницу.";
    throw error;
  }
} else if (url.protocol === "file:") {
  const fs = "node:fs/promises";
  const { readFile } = await import(/* @vite-ignore */ fs);
  installEngine(await WebAssembly.compile(await readFile(url)));
}

const encoder = new TextEncoder();
const decoder = new TextDecoder();

export function engine<T>(op: number, value: unknown): T {
  const data = encoder.encode(JSON.stringify(value));
  const input = wasm.sb_input(data.length);
  let result = 0;
  try {
    new Uint8Array(wasm.memory.buffer, input, data.length).set(data);
    result = wasm.sb_rank(op, input, data.length);
    if (!result) throw new Error("Некорректные данные для подбора музыки");
    // Allocations may grow memory and invalidate the input view.
    const output = new Uint8Array(wasm.memory.buffer, result);
    return JSON.parse(decoder.decode(output.subarray(0, output.indexOf(0))));
  } finally {
    if (result) wasm.sb_rank_free(result);
    wasm.sb_release(input, data.length);
  }
}

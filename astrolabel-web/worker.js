// Draws charts off the page's own thread, so the page never freezes. The page
// starts several of these, each drawing one strip.
const ready = WebAssembly.instantiateStreaming(fetch('astrolabel.wasm')).then(r => r.instance.exports);

onmessage = async ({ data: q }) => {
  try {
    const wasm = await ready;
    const give = bytes => {
      const p = wasm.alloc(bytes.length);
      new Uint8Array(wasm.memory.buffer, p, bytes.length).set(bytes);
      return p;
    };
    const out = k => new Uint8Array(wasm.memory.buffer, wasm.out_ptr(k), wasm.out_len(k)).slice();
    if (q.strips) {
      wasm.finish(give(q.strips), q.strips.length);
      postMessage({ id: q.id, file: out(0) });
      return;
    }
    // Canvas pixels are RGBA.
    const n = q.pw * q.ph, rgb = new Uint8Array(3 * n);
    for (let i = 0; i < n; i++) for (let c = 0; c < 3; c++) rgb[3 * i + c] = q.rgba[4 * i + c];
    const text = new TextEncoder().encode(q.message);
    const w = wasm.encode(give(rgb), q.pw, q.ph, give(text), text.length, q.width, q.height, q.mono, q.screen, q.ps, q.fine, q.part, q.parts);
    const say = new TextDecoder().decode(out(2));
    if (!w) return postMessage({ id: q.id, error: say });
    const strip = out(0), small = out(1);
    postMessage({ id: q.id, strip, small, w, say }, [strip.buffer, small.buffer]);
  } catch (e) {
    postMessage({ id: q.id, error: 'Something went wrong: ' + e.message, broken: true });
  }
};

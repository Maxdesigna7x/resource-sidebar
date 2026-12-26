// Run with node tests/gpu-row.mjs. No running GNOME session required.
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';
import vm from 'node:vm';

for (const dir of ['resource-sidebar@randy.local', 'compat/gnome46']) {
    const js = readFileSync(new URL(`../${dir}/extension.js`, import.meta.url), 'utf8');
    const helpers = js.slice(js.indexOf('const valid ='), js.indexOf('function rate('));
    const memory = vm.runInNewContext(helpers + '\ngpuMemory');
    assert.equal(memory({used_mib: 1024, total_mib: 12288}), '1.0 / 12.0 GiB');
    assert.equal(memory({used_mib: 2048, total_mib: 8192}), '2.0 / 8.0 GiB');
    assert.equal(memory({integrated: true, total_mib: 512}), 'RAM compartida');
    assert.equal(memory({integrated: true}), 'RAM compartida');
    assert.equal(memory({total_mib: 0}), '—');
    assert.equal(memory({}), '—');
    console.log(dir, 'OK');
}

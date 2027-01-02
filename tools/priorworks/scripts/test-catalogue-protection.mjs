// Regression for startup preservation when persistent model ownership cannot be read.
import assert from "node:assert/strict";
import test from "node:test";
import { memoryStore, readCatalogue, writeCatalogue, openCatalogue, sweep } from "../dist/app.js";

const healthy = { weights: {}, models: [{ id: "live", name: "Retained", members: 1, expires: 0 }, { id: "old", name: "Expired", members: 1, expires: 1 }] };
async function seeded(text) {
    const store = memoryStore();
    await store.put("catalogue.json", new Blob([text]));
    await store.put("model-live-m0", new Blob(["live"]));
    await store.put("model-old-m0", new Blob(["old"]));
    await store.put("model-orphan-m0", new Blob(["orphan"]));
    await store.put("weights-classifier", new Blob(["weights"]));
    return store;
}
async function contents(store) {
    const out = {};
    for (const key of await store.keys()) out[key] = await (await store.get(key)).text();
    return out;
}
test("unreadable saved catalogue does not authorize deleting persistent models", async () => {
    for (const raw of ["{malformed", "null", "[]", "{}", JSON.stringify({ weights: [], models: [] }), JSON.stringify({ models: "not a list" }), JSON.stringify({ models: [{ ...healthy.models[0], members: null }] }), JSON.stringify({ models: [{ ...healthy.models[0], expires: "invalid" }] }), JSON.stringify({ models: [healthy.models[0], healthy.models[0]] })]) {
        const store = await seeded(raw);
        const before = await contents(store);
        await assert.rejects(() => readCatalogue(store));
        const session = await openCatalogue(store);
        assert.equal(session.catalogueUnreadable, true);
        assert.notEqual(session.store, store);
        assert.deepEqual(session.catalogue, { weights: {}, models: [] });
        assert.deepEqual(await sweep(session.store, session.catalogue, 5000), []);
        await session.store.put("weights-classifier", new Blob(["session download"]));
        await writeCatalogue(session.store, session.catalogue);
        assert.deepEqual(await contents(store), before);
    }
});
test("missing catalogue cannot establish orphan ownership, but a new or legacy weights-only store can open", async () => {
    const withModels = await seeded("{}");
    await withModels.del("catalogue.json");
    const before = await contents(withModels);
    const session = await openCatalogue(withModels);
    assert.equal(session.catalogueUnreadable, true);
    await sweep(session.store, session.catalogue, 5000);
    assert.deepEqual(await contents(withModels), before);
    const onlyWeights = memoryStore();
    await writeCatalogue(onlyWeights, { weights: { classifier: { bytes: 4 } } });
    const legacy = await openCatalogue(onlyWeights);
    assert.equal(legacy.catalogueUnreadable, false);
    assert.equal(legacy.store, onlyWeights);
    assert.deepEqual(legacy.catalogue.models, []);
});
test("transient read failure uses memory for this session, then valid retry restores the real catalogue", async () => {
    const store = await seeded(JSON.stringify(healthy));
    const realGet = store.get;
    let fail = true;
    const flaky = { ...store, async get(k) { if (k === "catalogue.json" && fail) { fail = false; throw new Error("temporary read failure"); } return realGet(k); } };
    const before = await contents(store);
    const session = await openCatalogue(flaky);
    assert.equal(session.catalogueUnreadable, true);
    await sweep(session.store, session.catalogue, 5000);
    await session.store.put("model-session-m0", new Blob(["new"]));
    assert.deepEqual(await contents(store), before);
    const retry = await openCatalogue(flaky);
    assert.equal(retry.catalogueUnreadable, false);
    assert.equal(retry.store, flaky);
    assert.deepEqual(retry.catalogue, healthy);
});
test("healthy catalogue retains ownership and normal expiry/orphan cleanup", async () => {
    const store = await seeded(JSON.stringify(healthy));
    const session = await openCatalogue(store);
    assert.equal(session.catalogueUnreadable, false);
    assert.equal(session.store, store);
    assert.deepEqual(await sweep(store, session.catalogue, 5000), ["Expired"]);
    assert.deepEqual((await store.keys()).sort(), ["catalogue.json", "model-live-m0", "weights-classifier"]);
    const fresh = memoryStore();
    const empty = await openCatalogue(fresh);
    assert.equal(empty.catalogueUnreadable, false);
    assert.equal(empty.store, fresh);
    assert.deepEqual(empty.catalogue, { weights: {}, models: [] });
});

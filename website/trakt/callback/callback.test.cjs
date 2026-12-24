const assert = require("node:assert/strict");
const test = require("node:test");
const { appCallback } = require("./callback.js");

test("forwards only the authorization code and state to the fixed app scheme", () => {
  const result = new URL(appCallback("?code=a%2B%26%3Fb&state=fixture&redirect_uri=https%3A%2F%2Fevil.example&access_token=discard"));
  assert.equal(result.protocol, "reelsignal:");
  assert.equal(result.hostname, "trakt");
  assert.deepEqual([...result.searchParams], [["code", "a+&?b"], ["state", "fixture"]]);
});

test("rejects missing, duplicate, empty, oversized or denied OAuth responses", () => {
  for (const search of ["", "?code=x", "?state=y", "?code=&state=y", "?code=x&state=", "?code=x&code=y&state=z", "?code=x&state=y&state=z", "?code=x&state=y&error=access_denied", `?code=${"x".repeat(4097)}&state=y`]) {
    assert.equal(appCallback(search), null);
  }
});

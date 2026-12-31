import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const schemaPath = path.join(root, "schemas", "apps.schema.json");
const schema = JSON.parse(readFileSync(schemaPath, "utf8"));

assert.equal(schema.$schema, "https://json-schema.org/draft/2020-12/schema");
assert.equal(schema.type, "object");
assert.ok(Array.isArray(schema.required) && schema.required.includes("apps"));
const app = schema.$defs?.app;
assert.ok(app && app.type === "object", "missing $defs.app");
for (const key of ["id", "workingDirectory", "jar", "classpath", "mainClass", "ports", "secretEnv", "git", "healthCheck", "autoRestart", "group", "build", "openUrls"]) {
  assert.ok(key in app.properties, `missing app property: ${key}`);
}
assert.ok(Array.isArray(app.oneOf) && app.oneOf.length === 2, "expected jar / classpath oneOf");

console.log("Schema check passed:", path.relative(root, schemaPath));

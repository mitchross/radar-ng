const configure = require("../../app.config");

test("crash reporting uses the private upload endpoint and keeps the token out of Expo config", () => {
  const env = process.env;
  try {
    process.env = { ...env, EXPO_PUBLIC_GLITCHTIP_DSN: "https://public@intake.example/1" };
    delete process.env.SENTRY_AUTH_TOKEN;
    const options = () => configure({ config: { plugins: ["expo-router"] } }).plugins[1];
    delete process.env.SENTRY_URL;
    expect(options).toThrow("SENTRY_URL");
    process.env.SENTRY_URL = "https://private.example/";
    expect(options()[1].disableAutoUpload).toBe(true);
    process.env.SENTRY_AUTH_TOKEN = "private-upload-test";
    expect(options()).toEqual(["@sentry/react-native/expo", expect.objectContaining({
      url: "https://private.example/", disableAutoUpload: false,
    })]);
    expect(JSON.stringify(options())).not.toContain("private-upload-test");
  } finally {
    process.env = env;
  }
});

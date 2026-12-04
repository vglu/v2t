/** Card 96: the name of a service never hides where the data really goes. */
import { describe, expect, it } from "vitest";
import { serviceLabel } from "./addInput";

describe("serviceLabel", () => {
  it.each([
    ["https://generativelanguage.googleapis.com/v1beta", "Google", "generativelanguage.googleapis.com"],
    ["speech.googleapis.com", "Google", "speech.googleapis.com"],
    ["speech.googleapis.com:8443", "Google", "speech.googleapis.com:8443"],
    ["https://api.openai.com/v1", "OpenAI", "api.openai.com"],
  ])("names %s and keeps its host", (address, name, host) => {
    expect(serviceLabel(address)).toEqual({ name, host });
  });

  it.each([
    ["https://googleapis.com.evil.test/v1", "googleapis.com.evil.test"],
    ["https://evilgoogleapis.com", "evilgoogleapis.com"],
    ["https://googleapis.com@evil.test", "evil.test"],
    ["http://example.org:9000/v1", "example.org:9000"],
  ])("shows %s by its whole host", (address, name) => {
    expect(serviceLabel(address)).toEqual({ name, host: null });
  });
});

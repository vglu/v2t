/** Card 135: a record transcribed with "auto" says which language was heard and can be made again in another. */
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import "../../i18n";
import type { QueueItem } from "../../types/queue";
import { DetectedLanguage } from "./DetectedLanguage";

afterEach(cleanup);

const done = (over: Partial<QueueItem> = {}): QueueItem => ({
  id: "a",
  kind: "file",
  source: "C:\\a.mp3",
  displayLabel: "a",
  language: null,
  detectedLanguage: "ru",
  transcriptPath: "C:\\Out\\a.txt",
  acquire: { status: "done", attempts: 1 },
  transcribe: { status: "done", attempts: 1 },
  ...over,
});

function view(item: QueueItem, disabled = false) {
  const onRedoIn = vi.fn();
  render(<DetectedLanguage item={item} disabled={disabled} onRedoIn={onRedoIn} />);
  return onRedoIn;
}

describe("the language whisper detected", () => {
  it("is named, and the record is made again in the language chosen", () => {
    const onRedoIn = view(done());
    expect(screen.getByText("Language detected as Russian. Wrong?")).toBeTruthy();
    expect(screen.queryByRole("combobox")).toBeNull();

    const choose = screen.getByRole("button", { name: "Choose language" });
    expect(choose.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(choose);
    expect(choose.getAttribute("aria-expanded")).toBe("true");

    const select = screen.getByRole("combobox", { name: "Speech language" }) as HTMLSelectElement;
    const values = [...select.options].map((o) => o.value);
    // Neither "auto" nor the language that was heard: both gave this text.
    expect(values).not.toContain("");
    expect(values).not.toContain("ru");
    expect(values).toContain("uk");
    // Choosing alone starts nothing: a keyboard walks the list.
    fireEvent.change(select, { target: { value: "uk" } });
    expect(onRedoIn).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: "Transcribe again" }));
    expect(onRedoIn).toHaveBeenCalledWith("uk");
  });

  it("names a language outside the list by its usual name", () => {
    view(done({ detectedLanguage: "be" }));
    expect(screen.getByText("Language detected as Belarusian. Wrong?")).toBeTruthy();
  });

  it("cannot start while another run goes on", () => {
    view(done(), true);
    fireEvent.click(screen.getByRole("button", { name: "Choose language" }));
    expect((screen.getByRole("button", { name: "Transcribe again" }) as HTMLButtonElement).disabled).toBe(
      true,
    );
  });

  it.each([
    ["a language was chosen", { language: "ru" }],
    ["nothing was detected", { detectedLanguage: undefined }],
    ["the text has no words", { noSpeech: true }],
    ["the record is not finished", { transcribe: { status: "pending" as const, attempts: 0 } }],
  ])("says nothing when %s", (_, over) => {
    const { container } = render(
      <DetectedLanguage item={done(over)} disabled={false} onRedoIn={() => {}} />,
    );
    expect(container.textContent).toBe("");
  });
});

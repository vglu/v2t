# 0002. Settings are saved at once, field by field

Status: accepted for the new settings screen (card 102). The old settings window still has its
draft and "Save" button until card 110 removes it.

## Decision

- The new screen has no "Save" button. A switch or a list is written when it changes; a typed field
  when it is left or Enter is pressed.
- A write reads `load_settings` first and replaces only the changed fields in that answer, because
  `save_settings` takes the whole structure. Writes go through the same queue as every other write.
- Every field says what happened to it: "Saved ✓", or "Could not save: <reason>" with "Try again".
  A value that was not written stays in the field, also after the screen is left (not after the app
  is closed). Nothing is saved silently.
- A saved secret is never put on the screen. An empty secret field changes nothing; a key is deleted
  only by its own button.
- One exception: the REST access token (card 104). Other programs need its value, so it is shown
  when the person presses "Show" and right after a new one is made. Until then its value is not in
  the page; a failed copy does not show it.

## Considered

A patch command in Rust. Not added: reading and writing in the frontend queue is enough for one
window. A write by REST between the read and the save is the remaining gap (only the bearer token
is written there).

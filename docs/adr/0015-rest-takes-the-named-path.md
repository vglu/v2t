# REST takes the path the request names

Status: accepted (owner's decision, 2026-12-28). Replaces the allowed-folders rule of card 46, part B.

A REST request may name any local file as `source` and any path as `options.outputDir`.
The list `apiServer.allowedFolders` is no longer read and has no control; a saved value stays in the settings file.

Why: the owner calls their own programs with paths they chose; a second list to keep in step with them only produced refusals.

What guards the server: it listens on 127.0.0.1 only and asks for the bearer token.

What follows: a program that holds the token can get the text of any audio, video, image or document this user can read,
and can write results anywhere this user can write, network shares included. Keep the token as a password.

Do not bring the folder list back without the owner's word.

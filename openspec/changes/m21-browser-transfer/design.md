# Design — transfer actions and write-back

## Upload before the browser sees a path

Paths are resolved and checked by this process first. Handing a missing path to `DOM.setFileInputFiles`
would surface a browser error about a path the caller cannot inspect, and could leak the paths of
other files in the error text. A clear `upload file not found:` is both safer and more useful.

## Drag as HTML5 events

`DataTransfer` + `DragEvent` is the sequence a page listens for, and it works without synthesizing a
mouse path. Pointer-coordinate widgets are explicitly out of scope: emulating those reliably is a
different feature with a much larger surface.

## Download: click, poll, restore

Chrome downloads asynchronously. The action sets `Browser.setDownloadBehavior` to `allow` with a
directory of its own, clicks, and polls for a complete file (ignoring `.crdownload`). Two details:

- the directory is per action, so a file from an earlier action cannot be returned by mistake;
- the policy is put back to `deny` afterwards, so a pooled session does not silently accept a
  download started by a later render.

The file crosses the wire as base64 in `download`; that is deliberately simple rather than a handle,
because a handle would need a lifetime and a serving endpoint the tool does not have.

## Write-back is opt-in and atomic

A cookie jar is a credential. Rewriting the caller's file on every fetch would be a surprising side
effect, so `FERRET_AUTH_WRITE_BACK` is off and names the file explicitly. The write goes through a
sibling temp file with `0600` and a rename: a crash cannot leave a truncated jar where a working one
was.

Local storage is read only for origins the file already names — CDP cannot enumerate origins, and
navigating to discover them would touch each site again.

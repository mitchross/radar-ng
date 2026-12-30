// Native signals bypass JS hooks. The ingest project also scrubs IPs and location fields.
type Crash = {
  user?: unknown;
  request?: unknown;
  breadcrumbs?: unknown;
  extra?: unknown;
  message?: string;
  exception?: { values?: { value?: string; stacktrace?: { frames?: {
    filename?: string; abs_path?: string; vars?: unknown;
  }[] } }[] };
};

export function scrubCrash<T extends Crash>(event: T): T {
  delete event.user;
  delete event.request;
  delete event.breadcrumbs;
  delete event.extra;
  delete event.message;
  for (const error of event.exception?.values ?? []) {
    // An exception message can contain the entire forecast URL, including coordinates.
    delete error.value;
    for (const frame of error.stacktrace?.frames ?? []) {
      delete frame.vars;
      if (frame.filename) frame.filename = frame.filename.split(/[?#]/, 1)[0];
      if (frame.abs_path) frame.abs_path = frame.abs_path.split(/[?#]/, 1)[0];
    }
  }
  return event;
}

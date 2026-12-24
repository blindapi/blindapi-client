// What can go wrong in a way the caller hears about. A reply that does not open is not among
// them: that ends a task quietly (its stop reason is `dropped`) and is no error anyone reports.

/** Every error of the service or of a request. */
export class BlindAPIError extends Error {
  override name = 'BlindAPIError';
}

/** A request got no answer: no connection, or it took too long. */
export class UnreachableError extends BlindAPIError {
  override name = 'UnreachableError';
}

/** The service does not take the token, or no account is signed in. */
export class NotSignedInError extends BlindAPIError {
  override name = 'NotSignedInError';
}

/** The service does not take the API key the client was given: it was revoked, its time is
 * up, or it is no key of the service's. The message says which, and where a new one is made;
 * signing in again does not help. It is a `NotSignedInError`: whoever handles that handles
 * this. */
export class ApiKeyError extends NotSignedInError {
  override name = 'ApiKeyError';
}

/** The service has no such thing for this account. */
export class NotFoundError extends BlindAPIError {
  override name = 'NotFoundError';
}

/** The service refused the request. `code` is stable and is what a program reads. */
export class RefusedError extends BlindAPIError {
  override name = 'RefusedError';
  readonly code: string;
  readonly detail: string;

  constructor(message: string, code: string, detail: string) {
    super(message);
    this.code = code;
    this.detail = detail;
  }
}

/** The service answered something the protocol does not describe. */
export class ProtocolError extends BlindAPIError {
  override name = 'ProtocolError';
}

/** Something on the service's side ended a session or a page. Asking again is allowed. */
export class ServerError extends BlindAPIError {
  override name = 'ServerError';
}

/** The service had no machine for the session and stopped looking. What was uploaded is still
 * there. Try again after a while, not at once. It is a `ServerError`: whoever handles that
 * handles this. */
export class CapacityError extends ServerError {
  override name = 'CapacityError';
}

/** A file of the model's release is not the one its hash names. */
export class ReleaseError extends BlindAPIError {
  override name = 'ReleaseError';
}

/** The place this device keeps its things could not be read or written. */
export class StoreError extends BlindAPIError {
  override name = 'StoreError';
}

/** The device has not been set up, or what it kept does not fit together. */
export class NotSetUpError extends BlindAPIError {
  override name = 'NotSetUpError';
}

/**
 * This device no longer uses its secret key: too many replies under it did not pass the
 * device's checks, or as many requests were sent under it as one key is used for. It is
 * thrown by a request that was under way when that happened; the next request, or the next
 * `session()`, makes a new key and sends its keys first, by itself, and the device works as
 * before. It is a `NotSetUpError`: whoever handles that handles this.
 */
export class KeyRetiredError extends NotSetUpError {
  override name = 'KeyRetiredError';
}

/** Something given to the client cannot be used as it is. */
export class UnusableError extends BlindAPIError {
  override name = 'UnusableError';
}

const KINDS: Record<string, new (message: string) => BlindAPIError> = {
  unreachable: UnreachableError,
  not_signed_in: NotSignedInError,
  api_key: ApiKeyError,
  not_found: NotFoundError,
  protocol: ProtocolError,
  server: ServerError,
  capacity: CapacityError,
  release: ReleaseError,
  store: StoreError,
  not_set_up: NotSetUpError,
  key_retired: KeyRetiredError,
  unusable: UnusableError,
};

/** What the WebAssembly module threw, as the client's error of the same kind. */
export function fromModule(thrown: unknown): BlindAPIError {
  const error = thrown as { message?: string; kind?: string; code?: string; detail?: string };
  const message = error?.message ?? 'the client could not go on';
  if (error?.kind === 'refused') return new RefusedError(message, error.code ?? '', error.detail ?? '');
  return new (KINDS[error?.kind ?? ''] ?? UnusableError)(message);
}

/** Run something of the WebAssembly module, with what it throws made the client's own. */
export function module<T>(work: () => T): T {
  try {
    return work();
  } catch (thrown) {
    throw fromModule(thrown);
  }
}

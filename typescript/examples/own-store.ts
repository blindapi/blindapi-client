// Stores of a program's own, for a machine whose disk is not kept: Postgres, Redis and S3.
// Each is written against the few calls it uses of its client library (`pg`, `ioredis`,
// `@aws-sdk/client-s3`), which the program brings; the library seals everything before it
// gets here, so these only keep bytes under names.

import { BlindAPI } from 'blindapi';
import type { OwnStore } from 'blindapi';

/** What is used of a `pg` Pool or Client. */
interface Postgres {
  query(text: string, values: unknown[]): Promise<{ rows: { value: Uint8Array }[]; rowCount: number | null }>;
}

export class PostgresStore implements OwnStore {
  // One table: CREATE TABLE blindapi (name text PRIMARY KEY, value bytea NOT NULL).
  readonly db: Postgres;

  constructor(db: Postgres) {
    this.db = db;
  }

  async get(name: string): Promise<Uint8Array | undefined> {
    const { rows } = await this.db.query('SELECT value FROM blindapi WHERE name = $1', [name]);
    return rows[0]?.value;
  }

  async put(name: string, value: Uint8Array): Promise<void> {
    await this.db.query('INSERT INTO blindapi (name, value) VALUES ($1, $2) ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value', [name, value]);
  }

  async remove(name: string): Promise<void> {
    await this.db.query('DELETE FROM blindapi WHERE name = $1', [name]);
  }

  async compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean> {
    // One statement each way, so no other write comes between the comparison and the write.
    const done =
      expected === undefined
        ? await this.db.query('INSERT INTO blindapi (name, value) VALUES ($1, $2) ON CONFLICT DO NOTHING', [name, value])
        : await this.db.query('UPDATE blindapi SET value = $1 WHERE name = $2 AND value = $3', [value, name, expected]);
    return done.rowCount === 1;
  }
}

export function onPostgres(db: Postgres): BlindAPI {
  // Everything goes into the store sealed with BLINDAPI_STORE_KEY; the API key signs the calls.
  const client = new BlindAPI({ baseUrl: 'https://api.example', store: new PostgresStore(db) });
  return client;
}

/** What is used of an `ioredis` client. */
interface Redis {
  getBuffer(key: string): Promise<Uint8Array | null>;
  set(key: string, value: Uint8Array): Promise<unknown>;
  del(key: string): Promise<unknown>;
  eval(script: string, keys: number, ...given: (string | Uint8Array)[]): Promise<unknown>;
}

/** Compares and writes in one step: Redis runs a script whole. */
const COMPARE_AND_SET = `
local now = redis.call('GET', KEYS[1])
if ARGV[1] == '0' then
  if now then return 0 end
elseif now ~= ARGV[2] then
  return 0
end
redis.call('SET', KEYS[1], ARGV[3])
return 1`;

export class RedisStore implements OwnStore {
  readonly redis: Redis;
  readonly prefix: string;

  constructor(redis: Redis, prefix = 'blindapi:') {
    this.redis = redis;
    this.prefix = prefix;
  }

  async get(name: string): Promise<Uint8Array | undefined> {
    return (await this.redis.getBuffer(this.prefix + name)) ?? undefined;
  }

  async put(name: string, value: Uint8Array): Promise<void> {
    await this.redis.set(this.prefix + name, value);
  }

  async remove(name: string): Promise<void> {
    await this.redis.del(this.prefix + name);
  }

  async compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean> {
    const given = expected === undefined ? ['0', ''] : ['1', expected];
    return (await this.redis.eval(COMPARE_AND_SET, 1, this.prefix + name, ...given, value)) === 1;
  }
}

/** What is used of the `S3` client of `@aws-sdk/client-s3`. */
interface S3 {
  getObject(input: { Bucket: string; Key: string }): Promise<{ Body?: { transformToByteArray(): Promise<Uint8Array> }; ETag?: string }>;
  putObject(input: { Bucket: string; Key: string; Body: Uint8Array; IfMatch?: string; IfNoneMatch?: string }): Promise<unknown>;
  deleteObject(input: { Bucket: string; Key: string }): Promise<unknown>;
}

export class S3Store implements OwnStore {
  readonly s3: S3;
  readonly bucket: string;
  readonly prefix: string;

  constructor(s3: S3, bucket: string, prefix = 'blindapi/') {
    this.s3 = s3;
    this.bucket = bucket;
    this.prefix = prefix;
  }

  async #read(name: string): Promise<{ value: Uint8Array; tag?: string } | undefined> {
    try {
      const found = await this.s3.getObject({ Bucket: this.bucket, Key: this.prefix + name });
      return { value: await found.Body!.transformToByteArray(), tag: found.ETag };
    } catch (failure) {
      if ((failure as Error).name === 'NoSuchKey') return undefined;
      throw failure;
    }
  }

  async get(name: string): Promise<Uint8Array | undefined> {
    return (await this.#read(name))?.value;
  }

  async put(name: string, value: Uint8Array): Promise<void> {
    await this.s3.putObject({ Bucket: this.bucket, Key: this.prefix + name, Body: value });
  }

  async remove(name: string): Promise<void> {
    await this.s3.deleteObject({ Bucket: this.bucket, Key: this.prefix + name });
  }

  async compareAndSet(name: string, expected: Uint8Array | undefined, value: Uint8Array): Promise<boolean> {
    // S3 writes only if the object is the one that was read (If-Match) or isn't there
    // (If-None-Match), so nothing written since comes between.
    const now = await this.#read(name);
    if (now === undefined ? expected !== undefined : expected === undefined || Buffer.compare(now.value, expected) !== 0) return false;
    // Without the object's tag there is no condition to write on, and an unconditional write could
    // go over another program's.
    if (now !== undefined && !now.tag) throw new Error(`S3 gave no ETag for ${name}: nothing is written without one`);
    const condition = now === undefined ? { IfNoneMatch: '*' } : { IfMatch: now.tag! };
    try {
      await this.s3.putObject({ Bucket: this.bucket, Key: this.prefix + name, Body: value, ...condition });
      return true;
    } catch (failure) {
      if (['PreconditionFailed', 'ConditionalRequestConflict'].includes((failure as Error).name)) return false;
      throw failure;
    }
  }
}

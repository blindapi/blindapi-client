"""Keep this device's things in a database, Redis or a bucket in place of a folder, for a
machine whose disk is not kept (a container, a platform that wipes it at every restart).

    BLINDAPI_STORE_KEY=... BLINDAPI_API_KEY=... python own_store.py < text.txt

Each store needs its own package (psycopg, redis or boto3), which this example doesn't install.
"""

from __future__ import annotations

import os
import sys
from typing import Optional

from blindapi import BlindAPI


class PostgresStore:
    # One table: CREATE TABLE blindapi (name text PRIMARY KEY, value bytea NOT NULL).
    def __init__(self, url: str):
        import psycopg

        self.db = psycopg.connect(url, autocommit=True)

    def get(self, name: str) -> Optional[bytes]:
        row = self.db.execute(
            "SELECT value FROM blindapi WHERE name = %s", (name,)
        ).fetchone()
        return bytes(row[0]) if row else None

    def put(self, name: str, value: bytes) -> None:
        self.db.execute(
            "INSERT INTO blindapi (name, value) VALUES (%s, %s)"
            " ON CONFLICT (name) DO UPDATE SET value = EXCLUDED.value",
            (name, value),
        )

    def remove(self, name: str) -> None:
        self.db.execute("DELETE FROM blindapi WHERE name = %s", (name,))

    def compare_and_set(
        self, name: str, expected: Optional[bytes], value: bytes
    ) -> bool:
        # One statement each way, so no other write comes between the comparison and the write.
        if expected is None:
            done = self.db.execute(
                "INSERT INTO blindapi (name, value) VALUES (%s, %s) ON CONFLICT DO NOTHING",
                (name, value),
            )
        else:
            done = self.db.execute(
                "UPDATE blindapi SET value = %s WHERE name = %s AND value = %s",
                (value, name, expected),
            )
        return done.rowcount == 1


# Redis compares and writes in one script, which nothing else runs between.
COMPARE_AND_SET = """
local kept = redis.call('GET', KEYS[1])
if ARGV[1] == 'new' then
  if kept then return 0 end
elseif kept ~= ARGV[2] then
  return 0
end
redis.call('SET', KEYS[1], ARGV[3])
return 1
"""


class RedisStore:
    def __init__(self, url: str, prefix: str = "blindapi:"):
        import redis

        self.redis = redis.Redis.from_url(url)
        self.prefix = prefix
        self.script = self.redis.register_script(COMPARE_AND_SET)

    def get(self, name: str) -> Optional[bytes]:
        return self.redis.get(self.prefix + name)

    def put(self, name: str, value: bytes) -> None:
        self.redis.set(self.prefix + name, value)

    def remove(self, name: str) -> None:
        self.redis.delete(self.prefix + name)

    def compare_and_set(
        self, name: str, expected: Optional[bytes], value: bytes
    ) -> bool:
        how = "new" if expected is None else "same"
        return (
            self.script(keys=[self.prefix + name], args=[how, expected or b"", value])
            == 1
        )


class S3Store:
    # S3's conditional writes: If-None-Match for a new thing, If-Match on the version read.
    def __init__(self, bucket: str, prefix: str = "blindapi/"):
        import boto3

        self.s3 = boto3.client("s3")
        self.bucket, self.prefix = bucket, prefix

    def _read(self, name: str):
        try:
            return self.s3.get_object(Bucket=self.bucket, Key=self.prefix + name)
        except self.s3.exceptions.NoSuchKey:
            return None

    def get(self, name: str) -> Optional[bytes]:
        found = self._read(name)
        return found["Body"].read() if found else None

    def put(self, name: str, value: bytes) -> None:
        self.s3.put_object(Bucket=self.bucket, Key=self.prefix + name, Body=value)

    def remove(self, name: str) -> None:
        self.s3.delete_object(Bucket=self.bucket, Key=self.prefix + name)

    def compare_and_set(
        self, name: str, expected: Optional[bytes], value: bytes
    ) -> bool:
        from botocore.exceptions import ClientError

        condition = {"IfNoneMatch": "*"}
        if expected is not None:
            found = self._read(name)
            if found is None or found["Body"].read() != expected:
                return False
            # Written only over the very version that was compared.
            condition = {"IfMatch": found["ETag"]}
        try:
            self.s3.put_object(
                Bucket=self.bucket, Key=self.prefix + name, Body=value, **condition
            )
        except ClientError as refused:
            if refused.response["Error"]["Code"] in (
                "PreconditionFailed",
                "ConditionalRequestConflict",
            ):
                return False
            raise
        return True


def main() -> None:
    text = sys.stdin.read()
    # Everything goes into the store sealed with BLINDAPI_STORE_KEY; the API key signs the calls.
    store = PostgresStore(os.environ["DATABASE_URL"])
    with BlindAPI("https://api.example", store=store) as client:
        found = client.tacet.find(text)
    for span in found.spans:
        print(span.label, text[span.start : span.end])


if __name__ == "__main__":
    main()

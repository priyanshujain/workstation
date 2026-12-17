use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use libsql::params::IntoParams;
use libsql::{Builder, Connection, OpenFlags, Row};
use tokio::runtime::Runtime;

pub struct Database {
    runtime: Runtime,
    connection: Connection,
}

impl Database {
    pub fn open(path: &Path, flags: OpenFlags) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread().build()?;
        let connection = runtime.block_on(async {
            Builder::new_local(path)
                .flags(flags)
                .build()
                .await?
                .connect()
        })?;
        connection.busy_timeout(Duration::from_secs(5))?;
        Ok(Self {
            runtime,
            connection,
        })
    }

    pub fn run(&self, script: &str) -> Result<()> {
        self.runtime
            .block_on(self.connection.execute_batch(script))?;
        Ok(())
    }

    pub fn execute(&self, sql: &str, values: impl IntoParams) -> Result<u64> {
        Ok(self
            .runtime
            .block_on(self.connection.execute(sql, values))?)
    }

    pub fn query<T>(
        &self,
        sql: &str,
        values: impl IntoParams,
        read: impl Fn(&Row) -> libsql::Result<T>,
    ) -> Result<Vec<T>> {
        self.runtime.block_on(async {
            let mut rows = self.connection.query(sql, values).await?;
            let mut found = Vec::new();
            while let Some(row) = rows.next().await? {
                found.push(read(&row)?);
            }
            Ok(found)
        })
    }

    pub fn transaction(&self, work: impl FnOnce() -> Result<()>) -> Result<()> {
        self.run("BEGIN IMMEDIATE")?;
        let done = work().and_then(|()| self.run("COMMIT"));
        if done.is_err() {
            let _ = self.run("ROLLBACK");
        }
        done
    }
}

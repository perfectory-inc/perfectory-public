// Fixture for tools/semgrep/rules/one-commit-per-table-per-pass.yml (`opengrep scan --test`). Not built.

async fn per_object(committer: &LakehouseDataCommitter, objects: &[PlannedObject]) -> anyhow::Result<()> {
    for object in objects {
        // ruleid: a-silver-load-commits-once-per-table-per-pass
        committer.append_at_head(request, head).await?;
        // ruleid: a-silver-load-commits-once-per-table-per-pass
        append(&committer, &catalog, TABLE, file, &object.object_key, head).await?;
    }
    // ruleid: a-silver-load-commits-once-per-table-per-pass
    committer.append_at_head_recording(request, head, properties).await?;
    // ruleid: a-silver-load-commits-once-per-table-per-pass
    committer.append_at_head_keeping_record(request, head).await?;
    // ruleid: a-silver-load-commits-once-per-table-per-pass
    committer.append(DataAppend { table_name: TABLE, contract, files: &files, batch: &batch, already_ingested: &held, summary }).await?;
    Ok(())
}

async fn per_pass(committer: &LakehouseDataCommitter, objects: &[PlannedObject]) -> anyhow::Result<()> {
    for object in objects {
        // ok: a-silver-load-commits-once-per-table-per-pass
        pass.add(&stage, &[object.object_key.clone()], Some(ROWS))?;
    }
    // ok: a-silver-load-commits-once-per-table-per-pass
    pass.commit(committer, &stage, None).await?;
    // ok: a-silver-load-commits-once-per-table-per-pass
    keys.append(&mut more);
    Ok(())
}

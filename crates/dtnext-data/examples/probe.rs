//! 内容包探针：验证 mmap + 索引可用。
//!
//! cargo run -p dtnext-data --example probe -- <pkg-dir> [table field key]

use dtnext_data::Package;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: probe <pkg-dir> [table field key]");
        return Ok(());
    }
    let pkg = Package::open(&args[1])?;
    println!(
        "package {} tables={}",
        &pkg.content_hash[..pkg.content_hash.len().min(16)],
        pkg.table_count()
    );

    if args.len() >= 5 {
        let (table_name, field, key) = (&args[2], &args[3], &args[4]);
        match pkg.table(table_name) {
            None => println!("table {table_name} not found"),
            Some(table) => {
                let index_fields: Vec<&str> = table.indexes.keys().map(|s| s.as_str()).collect();
                println!("indexes: {index_fields:?}");
                match table.get(field, key)? {
                    None => println!("{table_name}.{field}[{key}] = <miss>"),
                    Some(record) => {
                        let bytes = record.as_bytes();
                        let head = &bytes[..bytes.len().min(16)];
                        println!(
                            "{table_name}.{field}[{key}] -> record_offset={} head={:02x?}",
                            record.record_offset(),
                            head
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

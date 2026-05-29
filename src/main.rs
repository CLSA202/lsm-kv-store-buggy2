use std::env;
use lsmkv::Store;

fn main() {
    env_logger::init();
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: lsm-cli <db_path> <command> [args...]");
        eprintln!("Commands:");
        eprintln!("  put <key> <value>");
        eprintln!("  get <key>");
        eprintln!("  del <key>");
        std::process::exit(1);
    }

    let db_path = &args[1];
    let store = Store::open(db_path).expect("Failed to open store");

    match args[2].as_str() {
        "put" if args.len() == 5 => {
            store.put(args[3].as_bytes(), args[4].as_bytes()).expect("put failed");
            println!("OK");
        }
        "get" if args.len() == 4 => {
            match store.get(args[3].as_bytes()).expect("get failed") {
                Some(v) => println!("{}", String::from_utf8_lossy(&v)),
                None => println!("(not found)"),
            }
        }
        "del" if args.len() == 4 => {
            store.delete(args[3].as_bytes()).expect("delete failed");
            println!("OK");
        }
        _ => {
            eprintln!("Unknown command or wrong args");
            std::process::exit(1);
        }
    }
}

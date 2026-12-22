import sys
def generate(lines):
    out = "//! Generated for `qstar --bench`.\n\nuse std::collections::HashMap;\n\n"
    n = 0
    while len(out.splitlines()) < lines:
        out += (f"/// A record kept by shelf {n}.\n#[derive(Debug, Clone, Default)]\npub struct Record{n} {{\n    pub id: u64,\n    pub name: String,\n    pub tags: Vec<String>,\n    pub score: f64,\n}}\n\n"
                f"impl Record{n} {{\n    /// Builds one from a line like `id,name,score`.\n    pub fn parse(line: &str) -> Option<Self> {{\n        let mut parts = line.split(',');\n        let id = parts.next()?.trim().parse().ok()?;\n        let name = parts.next()?.trim().to_string();\n        let score: f64 = parts.next()?.trim().parse().unwrap_or({n}.5);\n        Some(Self {{ id, name, tags: vec![\"shelf-{n}\".into()], score }})\n    }}\n\n    pub fn rank(&self, weights: &HashMap<String, f64>) -> f64 {{\n        let bonus: f64 = self.tags.iter().filter_map(|t| weights.get(t)).sum();\n        if self.score > 0.0 {{ self.score * 1.25 + bonus }} else {{ bonus - {n} as f64 * 0.01 }}\n    }}\n}}\n\n"
                f"pub fn total_{n}(records: &[Record{n}]) -> f64 {{\n    // Skip the empty names: they come from blank lines.\n    records.iter().filter(|r| !r.name.is_empty()).map(|r| r.score).sum()\n}}\n\n")
        n += 1
    return "\n".join(out.splitlines()[:lines]) + "\n"
d = sys.argv[1]
import os
os.makedirs(d + "/src", exist_ok=True)
open(d + "/Cargo.toml", "w").write('[package]\nname = "bench"\nversion = "0.1.0"\nedition = "2021"\n')
open(d + "/src/main.rs", "w").write(generate(12000))
for i in range(20):
    open(d + f"/src/extra{i}.rs", "w").write(generate(1500))

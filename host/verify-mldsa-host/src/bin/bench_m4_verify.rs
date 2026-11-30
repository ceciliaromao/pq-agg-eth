//! Medição do tempo de verificação da prova agregada do M4 (composição
//! recursiva em modo compressed). O bench_m4 original só registra proving,
//! tamanho e tempo total; este harness gera a prova agregada de n sub-provas
//! uma vez e a verifica N vezes, para caracterizar a verificação como o M2/M3
//! fazem para o caso monolítico.
//!
//! Uso: cargo run --release -p verify-mldsa-host --bin bench_m4_verify -- <n> <reps>
//! (padrão: n=2, reps=30). Resultados em docs/results/m4_verification.csv,
//! acrescentados a cada execução.
//!
//! Para n grande, gerar as sub-provas e agregá-las no mesmo processo estoura
//! a memória (a memória das chamadas a `client.prove()` não é liberada, como
//! no M3). Nesse caso, em dois processos: `<n> <reps> <dir> gerar` salva as
//! sub-provas em <dir> e termina; `<n> <reps> <dir> agregar` as carrega,
//! agrega e mede a verificação.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::time::Instant;

use sp1_sdk::blocking::{EnvProver, Prover};
use sp1_sdk::ProvingKey;
use sp1_sdk::SP1ProofWithPublicValues;
use verify_mldsa_host::{aggregate, prove_sub_proofs, setup, setup_aggregate, SubProof};

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn stddev(values: &[f64], mean: f64) -> f64 {
    let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / values.len() as f64;
    variance.sqrt()
}

fn main() {
    let mut args = std::env::args().skip(1);
    let n: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(2);
    let reps: usize = args.next().and_then(|s| s.parse().ok()).unwrap_or(30);

    let sub_dir = args.next();
    let stage = args.next();

    let client = EnvProver::new();
    let sub_proving_key = setup(&client);

    let sub_path = |dir: &str, i: usize| Path::new(dir).join(format!("sub_{i}.bin"));

    if stage.as_deref() == Some("gerar") {
        let dir = sub_dir.expect("modo gerar exige <dir>");
        std::fs::create_dir_all(&dir).expect("não foi possível criar o diretório das sub-provas");
        let sub_proofs = prove_sub_proofs(&client, &sub_proving_key, n);
        for (i, sub) in sub_proofs.iter().enumerate() {
            sub.proof.save(sub_path(&dir, i)).expect("falha ao salvar sub-prova");
        }
        println!("n={n}: {n} sub-provas salvas em {dir}");
        return;
    }

    let aggregate_proving_key = setup_aggregate(&client);

    let sub_proofs = match (stage.as_deref(), sub_dir) {
        (Some("agregar"), Some(dir)) => (0..n)
            .map(|i| SubProof {
                proof: SP1ProofWithPublicValues::load(sub_path(&dir, i)).expect("falha ao carregar sub-prova"),
                vk: sub_proving_key.verifying_key().clone(),
            })
            .collect(),
        _ => prove_sub_proofs(&client, &sub_proving_key, n),
    };
    let outcome = aggregate(&client, &aggregate_proving_key, sub_proofs);
    let proof = outcome.result.unwrap_or_else(|e| panic!("n={n}: agregação falhou: {e}"));
    let proof_size_bytes = bincode::serialize(&proof).expect("falha ao serializar a prova").len();
    println!(
        "n={n}: prova agregada gerada em {:.2?}, tamanho {proof_size_bytes}B",
        outcome.proving_time
    );

    let results_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/results");
    std::fs::create_dir_all(&results_dir).expect("não foi possível criar docs/results");
    let csv_path = results_dir.join("m4_verification.csv");

    let existing_for_n = std::fs::read_to_string(&csv_path)
        .map(|s| s.lines().skip(1).filter(|l| l.split(',').next() == Some(&n.to_string())).count())
        .unwrap_or(0);

    let is_new_file = !csv_path.exists();
    let mut csv = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&csv_path)
        .expect("não foi possível abrir o CSV de resultados");
    if is_new_file {
        writeln!(csv, "n,repeticao,verification_time_ms,aggregation_proof_size_bytes")
            .expect("falha ao escrever cabeçalho do CSV");
    }

    let mut verify_ms: Vec<f64> = Vec::with_capacity(reps);
    for i in 1..=reps {
        let start = Instant::now();
        client
            .verify(&proof, aggregate_proving_key.verifying_key(), None)
            .unwrap_or_else(|e| panic!("n={n} repetição {i}: verificação falhou: {e}"));
        let elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

        writeln!(csv, "{n},{},{elapsed_ms},{proof_size_bytes}", existing_for_n + i)
            .expect("falha ao escrever linha do CSV");
        csv.flush().expect("falha ao gravar CSV em disco");
        verify_ms.push(elapsed_ms);
    }

    let verify_mean = mean(&verify_ms);
    println!("\n=== Resumo n={n} (N={reps}) ===");
    println!(
        "Verificação: média {:.2} ms, desvio padrão {:.2} ms",
        verify_mean,
        stddev(&verify_ms, verify_mean)
    );
    println!("Resultados salvos em {}", csv_path.display());
}

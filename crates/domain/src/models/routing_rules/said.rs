use super::{Routing, Skip, Spread};
use crate::Language;

pub fn skip_said(skip: Skip, language: Language) -> String {
    match skip {
        Skip::Missing => language
            .pick(
                "the account is no longer connected",
                "la cuenta ya no está conectada",
                "a conta não está mais conectada",
            )
            .to_owned(),
        Skip::Elsewhere => language
            .pick(
                "the account is of another provider than the model of this run",
                "la cuenta es de otro proveedor que el modelo de esta ejecución",
                "a conta é de outro provedor que o modelo desta execução",
            )
            .to_owned(),
        Skip::Blocked => language
            .pick(
                "the account is a person's own subscription, which this shared server does not use",
                "la cuenta es la suscripción personal de alguien, que este servidor compartido no usa",
                "a conta é a assinatura pessoal de alguém, que este servidor compartilhado não usa",
            )
            .to_owned(),
        Skip::Unmet => language
            .pick(
                "the account does not meet the data policy of this work",
                "la cuenta no cumple la política de datos de este trabajo",
                "a conta não atende à política de dados deste trabalho",
            )
            .to_owned(),
        Skip::Lapsed => language
            .pick(
                "the account's sign-in expired",
                "el inicio de sesión de la cuenta expiró",
                "o login da conta expirou",
            )
            .to_owned(),
        Skip::Capped { used, cap } => capped(used, cap, language),
    }
}

fn capped(used: f64, cap: u32, language: Language) -> String {
    let used = used.round();
    language.pick(
        format!("the account used {used}% of its plan window, past its limit of {cap}%"),
        format!("la cuenta usó {used}% de la ventana de su plan, más que su límite de {cap}%"),
        format!("a conta usou {used}% da janela do plano, acima do limite de {cap}% da conta"),
    )
}

pub fn refusal(routing: &Routing, language: Language, label: &dyn Fn(&str) -> String) -> String {
    let rules = routing.matched.iter().map(|name| format!("\"{name}\"")).collect::<Vec<_>>().join(", ");
    let reasons: Vec<String> = routing
        .skipped
        .iter()
        .map(|skipped| format!("{}: {}", label(&skipped.account), skip_said(skipped.skip, language)))
        .collect();
    let why = if reasons.is_empty() {
        language
            .pick(
                "the rules name no account",
                "las reglas no nombran ninguna cuenta",
                "as regras não nomeiam nenhuma conta",
            )
            .to_owned()
    } else {
        reasons.join("; ")
    };
    language.pick(
        format!("No AI account of the matching rules ({rules}) can be used now ({why}). Ask an administrator to review the AI routing rules."),
        format!("Ninguna cuenta de IA de las reglas que aplican ({rules}) se puede usar ahora ({why}). Pide a un administrador que revise las reglas de uso de IA."),
        format!("Nenhuma conta de IA das regras que valem ({rules}) pode ser usada agora ({why}). Peça a um administrador que revise as regras de uso de IA."),
    )
}

pub fn spread_said(spread: Spread, language: Language) -> &'static str {
    match spread {
        Spread::Order => language.pick("In order", "En orden", "Em ordem"),
        Spread::Rotate => language.pick("Rotate", "Alternar", "Revezar"),
        Spread::Headroom => language.pick("Most headroom", "Más holgura", "Mais folga"),
    }
}

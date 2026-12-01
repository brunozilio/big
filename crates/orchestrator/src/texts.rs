use domain::Language;
use domain::workflow::ItemId;

use crate::shared::Shared;

pub fn of_item(shared: &Shared, id: &ItemId) -> Language {
    shared.item(id).map(|item| crate::agent::language_of(shared, &item.input)).unwrap_or_default()
}

pub fn waiting_answer(language: Language) -> &'static str {
    language.pick(
        "the agent is waiting for an answer",
        "el agente espera una respuesta",
        "o agente espera uma resposta",
    )
}

pub fn is_waiting_answer(reason: Option<&str>) -> bool {
    Language::ALL.into_iter().any(|language| reason == Some(waiting_answer(language)))
}

pub fn usage_limit(language: Language, message: &str) -> String {
    language.pick(
        format!("the AI provider hit its usage limit: {message}"),
        format!("el proveedor de IA alcanzó su límite de uso: {message}"),
        format!("o provedor de IA atingiu o limite de uso: {message}"),
    )
}

pub fn interrupted(language: Language, what: &str) -> String {
    language.pick(
        format!("the server stopped in the middle of `{what}`; check what it did and run it again"),
        format!("el servidor se detuvo en medio de `{what}`; revisa lo que hizo y ejecútalo otra vez"),
        format!("o servidor parou no meio de `{what}`; confira o que ele fez e rode de novo"),
    )
}

pub const MOVED: &str = "This work was brought to another server. Use the folders below; paths of the former server that appear earlier in the conversation are the same files under the new folder, and what was not brought has to be made again.";

pub const LOST: &str = "The work in these folders goes on from its last save: the server that had it stopped, and what came after may be missing. Look at what is there before going on, do again what is missing, and tell the person plainly what was lost.";

pub fn moment(at: i64) -> String {
    jiff::Timestamp::from_millisecond(at).map(|at| at.strftime("%Y-%m-%d %H:%M:%S UTC").to_string()).unwrap_or_default()
}

pub fn lost_to_agent(since: Option<i64>, why: &str) -> String {
    match since {
        Some(at) => format!("last save: {}; not saved since: {why}", moment(at)),
        None => format!("it was never saved, so it starts over: {why}"),
    }
}

pub fn work_lost(language: Language, since: Option<i64>, why: &str) -> String {
    match since.map(moment) {
        Some(at) => language.pick(
            format!("The work goes on from the save of {at}; what came after may be lost: {why}"),
            format!("El trabajo sigue desde lo guardado el {at}; lo posterior puede haberse perdido: {why}"),
            format!("O trabalho segue do que foi salvo em {at}; o que veio depois pode ter se perdido: {why}"),
        ),
        None => language.pick(
            format!("The work was never saved and starts over: {why}"),
            format!("El trabajo nunca se guardó y empieza de nuevo: {why}"),
            format!("O trabalho nunca foi salvo e recomeça: {why}"),
        ),
    }
}

pub fn server_gone(language: Language) -> &'static str {
    language.pick(
        "the server that had it stopped before saving",
        "el servidor que lo tenía se detuvo antes de guardar",
        "o servidor que estava com ele parou antes de salvar",
    )
}

pub fn way_last(language: Language, since: Option<i64>) -> String {
    let at = since.map(moment).unwrap_or_default();
    language.pick(
        format!("try again to go on from the save of {at}, without what came after"),
        format!("inténtalo otra vez para seguir desde lo guardado el {at}, sin lo posterior"),
        format!("tente de novo para seguir do que foi salvo em {at}, sem o que veio depois"),
    )
}

pub fn way_fresh(language: Language) -> &'static str {
    language.pick(
        "try again to start over without it",
        "inténtalo otra vez para empezar de nuevo sin él",
        "tente de novo para recomeçar sem ele",
    )
}

pub fn repository_missing(language: Language, name: &str, why: &str) -> String {
    language.pick(
        format!("the repository {name} could not be brought to this server: {why}; run it again when it can"),
        format!("no se pudo traer el repositorio {name} a este servidor: {why}; ejecútalo otra vez cuando se pueda"),
        format!("o repositório {name} não pôde ser trazido para este servidor: {why}; rode de novo quando puder"),
    )
}

pub fn no_folder(language: Language, name: &str, folder: &str) -> String {
    language.pick(
        format!("the repository {name} has no folder on this machine ({folder})"),
        format!("el repositorio {name} no tiene carpeta en esta máquina ({folder})"),
        format!("o repositório {name} não tem pasta nesta máquina ({folder})"),
    )
}

pub fn no_remote(language: Language) -> &'static str {
    language.pick(
        "it has no remote and nothing of it was saved",
        "no tiene remoto y no se guardó nada de él",
        "ele não tem remoto e nada dele foi salvo",
    )
}

pub fn work_elsewhere(language: Language, place: &str, why: &str) -> String {
    language.pick(
        format!("the work in {place} cannot go on in this server: {why}"),
        format!("el trabajo en {place} no puede seguir en este servidor: {why}"),
        format!("o trabalho em {place} não pode continuar neste servidor: {why}"),
    )
}

pub fn work_of_another(language: Language, place: &str) -> String {
    language.pick(
        format!("the work in {place} belongs to someone else"),
        format!("el trabajo en {place} es de otra persona"),
        format!("o trabalho em {place} é de outra pessoa"),
    )
}

pub fn work_busy(language: Language, place: &str) -> String {
    language.pick(
        format!("another server is working in {place}; run it again when it ends"),
        format!("otro servidor está trabajando en {place}; ejecútalo otra vez cuando termine"),
        format!("outro servidor está trabalhando em {place}; rode de novo quando ele terminar"),
    )
}

pub fn never_saved(language: Language) -> &'static str {
    language.pick(
        "its folder is not here and was never saved",
        "su carpeta no está aquí y nunca se guardó",
        "a pasta dele não está aqui e nunca foi salva",
    )
}

pub fn save_missing(language: Language) -> &'static str {
    language.pick(
        "what was saved is not in the storage of this server",
        "lo que se guardó no está en el almacenamiento de este servidor",
        "o que foi salvo não está no armazenamento deste servidor",
    )
}

pub fn save_broken(language: Language) -> &'static str {
    language.pick(
        "what was saved is not what is in the storage",
        "lo que se guardó no es lo que está en el almacenamiento",
        "o que foi salvo não é o que está no armazenamento",
    )
}

pub fn not_restored(language: Language, place: &str, why: &str) -> String {
    language.pick(
        format!("the work in {place} could not be put back: {why}"),
        format!("no se pudo reponer el trabajo en {place}: {why}"),
        format!("o trabalho em {place} não pôde ser reposto: {why}"),
    )
}

pub fn commit_missing(language: Language, commit: &str) -> String {
    let commit: String = commit.chars().take(12).collect();
    language.pick(
        format!("the commit {commit}, where the last step left it, is not in the repository"),
        format!("el commit {commit}, donde lo dejó la última etapa, no está en el repositorio"),
        format!("o commit {commit}, onde a última etapa deixou, não está no repositório"),
    )
}

pub fn not_git(language: Language, name: &str) -> String {
    language.pick(
        format!("{name} is not a git repository"),
        format!("{name} no es un repositorio git"),
        format!("{name} não é um repositório git"),
    )
}

pub fn not_loaded(language: Language, reason: &str) -> String {
    language.pick(
        format!("the workflow could not be loaded: {reason}"),
        format!("no se pudo cargar el workflow: {reason}"),
        format!("o workflow não pôde ser carregado: {reason}"),
    )
}

pub fn failed(language: Language, message: &str) -> String {
    language.pick(
        format!("the workflow failed: {message}"),
        format!("el workflow falló: {message}"),
        format!("o workflow falhou: {message}"),
    )
}

fn changed(language: Language) -> &'static str {
    language.pick(
        "the workflow code changed and does not replay the history",
        "el código del workflow cambió y no reproduce el historial",
        "o código do workflow mudou e não reproduz o histórico",
    )
}

pub fn workflow_changed(language: Language, message: &str) -> String {
    format!("{}: {message}", changed(language))
}

pub fn is_workflow_changed(reason: &str) -> bool {
    Language::ALL.into_iter().any(|language| reason.starts_with(changed(language)))
}

pub fn parent_stopped_waiting(language: Language) -> &'static str {
    language.pick("the parent no longer waits", "el padre ya no espera", "o pai não espera mais")
}

pub fn parent_finished(language: Language) -> &'static str {
    language.pick("the parent finished", "el padre terminó", "o pai terminou")
}

pub fn cancelled_by_watcher(language: Language) -> &'static str {
    language.pick(
        "cancelled by whoever follows the item",
        "cancelado por quien sigue el ítem",
        "cancelado por quem acompanha o item",
    )
}

pub fn killed(language: Language) -> &'static str {
    language.pick(
        "stopped at once by the kill switch",
        "detenido al instante por el corte",
        "parado na hora pelo corte",
    )
}

pub fn escaped(language: Language, gate: &str, step: &str, workflow: &str) -> String {
    language.pick(
        format!("Evaluation: {gate} let a {step} defect through ({workflow})"),
        format!("Evaluación: {gate} dejó pasar un defecto de {step} ({workflow})"),
        format!("Avaliação: {gate} deixou passar um defeito de {step} ({workflow})"),
    )
}

pub fn recurring(language: Language, step: &str, count: u64, workflow: &str) -> String {
    language.pick(
        format!("Factory: {step} failed {count} times ({workflow})"),
        format!("Fábrica: {step} falló {count} veces ({workflow})"),
        format!("Fábrica: {step} falhou {count} vezes ({workflow})"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_text_reads_in_the_chosen_language_and_a_marker_is_known_in_any() {
        assert_eq!(failed(Language::English, "x"), "the workflow failed: x");
        assert_eq!(failed(Language::Portuguese, "x"), "o workflow falhou: x");
        assert_eq!(recurring(Language::Spanish, "develop", 3, "default"), "Fábrica: develop falló 3 veces (default)");
        for language in Language::ALL {
            assert!(is_waiting_answer(Some(waiting_answer(language))));
            assert!(is_workflow_changed(&workflow_changed(language, "seq 3")));
        }
        assert!(!is_waiting_answer(Some("other")) && !is_waiting_answer(None));
    }
}

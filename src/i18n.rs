//! Backend strings: notifications, the daily digest, API errors and the offline page.
//! One process serves one owner, so the current language is process-wide: set when the
//! app loads, and again when the settings page saves.
//! Internal codes ("shutting down", "no fresh backup", ...) stay stable in the store;
//! only what a person reads goes through this table.

use std::sync::atomic::{AtomicBool, Ordering};

static FRENCH: AtomicBool = AtomicBool::new(false);

pub fn set_language(language: &str) {
    FRENCH.store(language == "fr", Ordering::Relaxed);
}

pub fn language() -> &'static str {
    if FRENCH.load(Ordering::Relaxed) { "fr" } else { "en" }
}

/// The strings of the configured language; English unless "fr" was set.
pub fn s() -> &'static Strings {
    strings(language())
}

pub fn strings(language: &str) -> &'static Strings {
    if language == "fr" { &FR } else { &EN }
}

/// Fills `{name}` placeholders: `fill(s().digest_failed, &[("n", "2".into())])`.
pub fn fill(template: &str, values: &[(&str, String)]) -> String {
    let mut out = template.to_string();
    for (name, value) in values {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

macro_rules! strings {
    ($($field:ident: $en:expr, $fr:expr;)*) => {
        pub struct Strings { $(pub $field: &'static str,)* }
        pub static EN: Strings = Strings { $($field: $en,)* };
        pub static FR: Strings = Strings { $($field: $fr,)* };
        /// Every (name, English, French) triple, for the parity test.
        #[cfg(test)]
        pub fn pairs() -> Vec<(&'static str, &'static str, &'static str)> {
            vec![$((stringify!($field), $en, $fr),)*]
        }
    };
}

strings! {
    // Reason codes stored on updates, shown in the UI and in notifications.
    reason_out_of_memory: "out of memory", "mémoire épuisée";
    reason_restart_loop: "restarting in a loop", "redémarre en boucle";
    reason_healthcheck: "healthcheck failing", "healthcheck en échec";
    reason_exited: "stopped on its own", "s’est arrêté tout seul";
    reason_probe: "the probe no longer answers", "la sonde ne répond plus";
    reason_removed: "service removed", "service supprimé";
    reason_seen_late: "seen too late to cover the window", "vue trop tard pour couvrir la fenêtre";
    reason_approval: "waiting for your OK", "attend ton OK";
    reason_major: "major version", "version majeure";
    reason_breaking: "breaking change", "changement cassant";
    reason_no_backup: "no recent backup", "pas de sauvegarde récente";
    reason_backup_failed: "the backup failed, the detail is in Dozy's log", "la sauvegarde a échoué, le détail est dans le journal de Dozy";
    reason_no_summary: "summary unavailable", "résumé indisponible";
    reason_apply_failed: "the update could not be applied", "la mise à jour n’a pas pu s’appliquer";
    reason_never_started: "the container never started", "le conteneur n’a jamais démarré";
    reason_maturing: "left to mature", "laissée mûrir";
    reason_found_on_request: "found at your request", "trouvée à ta demande";
    reason_interrupted: "interrupted, then repaired", "interrompue, puis réparée";
    reason_not_waiting: "this update is no longer waiting", "cette mise à jour n’attend plus";
    reason_changed_since: "the service changed since the check", "le service a changé depuis la vérification";
    reason_excluded: "service excluded from updates", "service exclu des mises à jour";
    reason_shutting_down: "Dozy is restarting, try again in a moment", "Dozy redémarre, réessaie dans un instant";
    reason_asked: "at your request", "à ta demande";
    reason_failed: "failed", "échec";
    reason_skipped: "this version was skipped", "cette version a été sautée";
    reason_snoozed: "snoozed, it will be proposed again on its own", "reportée, elle sera reproposée d’elle-même";
    reason_snooze_expired: "the snooze ended", "le report est terminé";
    reason_pinned: "service pinned until its date", "service épinglé jusqu’à sa date";
    reason_risk_score: "risk score at or above your threshold", "score de risque au seuil ou au-dessus";
    reason_unknown_risk: "risk unknown (no notes to analyze)", "risque inconnu (aucune note à analyser)";
    reason_restarted: "restarted during verification", "redémarré pendant la vérification";
    reason_health_starting: "healthcheck still starting", "healthcheck encore en démarrage";
    reason_probe_not_answering: "the probe did not answer during verification", "la sonde n’a pas répondu pendant la vérification";
    reason_log_errors: "error spike in the recent logs", "pic d’erreurs dans les logs récents";
    reason_not_running: "not running at the end of verification", "ne roulait pas à la fin de la vérification";
    reason_stopped: "stopped during verification", "arrêté pendant la vérification";
    reason_verified: "verified healthy", "vérifié en santé";

    // Notifications (ntfy and Web Push share these).
    notify_update_failed_title: "Dozy: an update failed", "Dozy : une mise à jour a échoué";
    notify_previous_restored: "The previous image is back.", "L’ancienne image est remise.";
    notify_restart_failed: "Restarting it failed: check the service now.", "La remise en route a échoué : vérifie le service maintenant.";
    notify_not_undone_page: "Nothing was undone: \"Back to the previous version\" is on the page.", "Rien n’a été annulé : « Revenir à la version précédente » est sur la page.";
    notify_not_undone_gone: "Nothing was undone, and the previous image is gone.", "Rien n’a été annulé, et l’ancienne image n’est plus là.";
    notify_rollback_recommended: "Rollback is recommended: open Dozy and roll back in one click from Home or this update's page.", "Retour en arrière recommandé : ouvre Dozy et reviens en un clic depuis l’accueil ou la page de cette mise à jour.";
    notify_batch_failed_title: "Dozy: a batch stopped", "Dozy : un lot s’est arrêté";
    notify_batch_failed: "The approved batch applied {applied} updates, then the next step failed: {error}. {remaining} never ran; rollbacks are on Home.", "Le lot approuvé a appliqué {applied} mises à jour, puis l’étape suivante a échoué : {error}. {remaining} n’ont jamais roulé ; les retours arrière sont sur l’accueil.";
    notify_batch_dropped_title: "Dozy: a batch ran nothing", "Dozy : un lot n’a rien appliqué";
    notify_batch_dropped: "The approved batch reached its window, but rechecking dropped all {dropped} steps: the plan had moved on, so nothing ran. The outcome is on Home.", "Le lot approuvé a atteint sa fenêtre, mais la revérification a retiré les {dropped} étapes : le plan avait changé, rien n’a roulé. Le résultat est sur l’accueil.";
    notify_batch_expired_title: "Dozy: a batch expired", "Dozy : un lot a expiré";
    notify_batch_expired: "The approved batch ({dropped} updates) missed its window by more than a day and expired without running. Approve a fresh plan from Home.", "Le lot approuvé ({dropped} mises à jour) a manqué sa fenêtre de plus d’une journée et a expiré sans rouler. Approuve un nouveau plan depuis l’accueil.";
    notify_verification_degraded_title: "Dozy: an update looks degraded", "Dozy : une mise à jour semble dégradée";
    notify_verification_degraded: "{name} {version} : {reason}.", "{name} {version} : {reason}.";
    notify_backup_incomplete_title: "Dozy: incomplete backup", "Dozy : sauvegarde incomplète";
    notify_backup_incomplete: "{name}: its backup is done and the update follows, but the job reported an error elsewhere. The detail is in Dozy's log.", "{name} : sa sauvegarde est faite et la mise à jour suit, mais la tâche a signalé une erreur ailleurs. Le détail est dans le journal de Dozy.";
    notify_deploy_no_change_title: "Dozy: deployment with no effect", "Dozy : déploiement sans effet";
    notify_deploy_no_change: "{name}: no image changed.", "{name} : aucune image n’a changé.";
    notify_deploy_ok_title: "Dozy: deployment succeeded", "Dozy : déploiement réussi";
    notify_deploy_ok: "{name} is healthy.", "{name} est en santé.";
    notify_deploy_failed_title: "Dozy: deployment failed", "Dozy : déploiement en échec";
    notify_push_failed: "push: {n} failed", "push : {n} en échec";
    notify_pin_expiring_title: "Dozy: a pin expires soon", "Dozy : une épingle expire bientôt";
    notify_pin_expiring: "{name} is pinned until {date}. After that, updates follow its lane again; the lane itself never changed.", "{name} est épinglé jusqu’au {date}. Ensuite, les mises à jour suivront de nouveau sa voie ; la voie elle-même n’a jamais changé.";
    push_test_title: "Dozy: test notification", "Dozy : notification de test";
    push_test_body: "Notifications work on this device.", "Les notifications fonctionnent sur cet appareil.";

    // The daily digest.
    digest_waiting_title: "Dozy: {n} waiting", "Dozy : {n} en attente";
    digest_nothing_title: "Dozy: nothing to settle", "Dozy : rien à régler";
    digest_one_failed_title: "Dozy: 1 failure", "Dozy : 1 échec";
    digest_failed_title: "Dozy: {n} failures", "Dozy : {n} échecs";
    digest_none: "No updates since yesterday.", "Aucune mise à jour depuis hier.";
    digest_counts: "Updates: {total}. Healthy: {ok}, untested: {untested}, under watch: {watching}, failed: {failed}, waiting: {waiting}.", "Mises à jour : {total}. Saines : {ok}, non testées : {untested}, sous surveillance : {watching}, en échec : {failed}, en attente : {waiting}.";
    digest_rolled_back: ", previous image restored", ", ancienne image remise";
    digest_rollback_recommended: ", rollback recommended ({reason})", ", retour en arrière recommandé ({reason})";
    digest_verified: ", verified healthy", ", vérifié en santé";
    digest_waiting_line: "waiting ({reason})", "en attente ({reason})";
    digest_no_notes: "no notes found", "aucune note trouvée";
    digest_more: "… and {n} more.", "… et {n} de plus.";
    digest_no_summary: "Updates without a summary: {n}.", "Mises à jour sans résumé : {n}.";
    digest_new_versions: "New versions (to change in the compose file): {list}", "Nouvelles versions (à changer dans le compose) : {list}";
    digest_major: " (major)", " (majeure)";
    digest_failed_deploys: "Failed deployments: {n}.", "Déploiements en échec : {n}.";
    digest_pins_expiring: "Pins expiring soon: {list}", "Épingles qui expirent bientôt : {list}";
    digest_risk: "risk {level} ({score}/100): {reason}", "risque {level} ({score}/100) : {reason}";
    digest_risk_unknown: "risk unknown: {reason}", "risque inconnu : {reason}";
    risk_level_low: "low", "faible";
    risk_level_medium: "medium", "moyen";
    risk_level_high: "high", "élevé";
    risk_level_unknown: "unknown", "inconnu";
    risk_reason_breaking: "breaking change named in the notes", "changement cassant nommé dans les notes";
    risk_reason_db_migration: "database migration", "migration de base de données";
    risk_reason_removed: "something was removed", "quelque chose a été supprimé";
    risk_reason_config_change: "configuration change needed", "changement de configuration requis";
    risk_reason_new_permissions: "new permissions needed", "nouvelles permissions requises";
    risk_reason_deprecated: "deprecation announced", "dépréciation annoncée";
    risk_reason_security_fix: "security fix", "correctif de sécurité";
    risk_reason_feature: "new feature", "nouvelle fonctionnalité";
    risk_reason_bugfix: "bug fixes", "corrections de bugs";
    risk_reason_bugfix_only: "bug fixes only", "corrections de bugs seulement";
    risk_reason_patch_release: "quiet patch release", "version patch sans signal";
    risk_reason_unclassified_notes: "notes with no known signal", "notes sans signal connu";
    risk_reason_no_notes: "no notes found", "aucune note trouvée";
    risk_reason_notes_unavailable: "notes could not be fetched", "notes impossibles à récupérer";
    risk_reason_not_analyzed: "notes not analyzed yet", "notes pas encore analysées";
    risk_reason_rebuild: "image rebuild, same application version", "reconstruction d’image, même version de l’application";
    risk_reason_ai_high_risk: "the summarizer rates it high risk", "le résumeur le juge à risque élevé";
    risk_reason_ai_breaking_quote: "the summarizer quoted a breaking change", "le résumeur a cité un changement cassant";

    // API errors shown in the interface.
    api_page_unavailable: "Page unavailable. See Dozy's log.", "Page indisponible. Voir le journal de Dozy.";
    api_reload: "Reload the page, then try again.", "Recharge la page puis recommence.";
    api_login_proxy: "Log in through the reverse proxy.", "Connecte-toi via le reverse proxy.";
    api_unknown_update: "Unknown update.", "Mise à jour inconnue.";
    api_not_waiting: "This update is no longer waiting.", "Cette mise à jour n’est plus en attente.";
    api_guards_changed: "The guards changed since this was shown: look again.", "Les protections ont changé depuis l’affichage : regarde à nouveau.";
    api_unknown_service: "Unknown service.", "Service inconnu.";
    api_snooze_days: "Snooze for 1, 7 or 30 days.", "Reporte de 1, 7 ou 30 jours.";
    api_pin_until: "A pin needs an expiry date in the future.", "Une épingle a besoin d’une date d’expiration future.";
    api_pin_too_long: "A pin lasts at most 90 days. For longer, use the never lane.", "Une épingle dure au plus 90 jours. Pour plus long, utilise la voie « jamais ».";
    api_notes_source: "The notes source is written owner/repo.", "La source des notes s’écrit owner/repo.";
    api_notifications_unavailable: "Notifications unavailable.", "Notifications indisponibles.";
    api_invalid_subscription: "Invalid notification subscription.", "Abonnement aux notifications invalide.";
    api_cannot_save_device: "Could not register this device.", "Impossible d’enregistrer cet appareil.";
    api_cannot_remove_device: "Could not remove this device.", "Impossible de retirer cet appareil.";
    api_notification_failed: "Sending the notification failed.", "L’envoi de la notification a échoué.";
    api_address_scheme: "The address must start with http:// or https://.", "L’adresse doit commencer par http:// ou https://.";
    api_address_changed: "The address changed: enter the key again.", "L’adresse a changé : saisis la clé de nouveau.";
    api_secret_external: "This secret comes from the environment or a configuration file: change it there.", "Ce secret vient de l’environnement ou d’un fichier de configuration : change-le là.";
    api_address_locked: "The stored secret comes from the environment or a configuration file and would follow the new address. Remove it there first.", "Le secret vient de l’environnement ou d’un fichier de configuration et suivrait la nouvelle adresse. Retire-le là d’abord.";
    api_ntfy_token_dropped: "The address changed: the ntfy token was removed, enter it again.", "L’adresse a changé : le token ntfy a été retiré, saisis-le de nouveau.";
    api_webhook_name: "a webhook name takes letters, digits, - _ and . only", "un nom de webhook prend seulement des lettres, des chiffres, - _ et .";
    api_ntfy_pair: "The ntfy URL and topic must be set together.", "L’URL et le topic ntfy vont ensemble.";
    check_nothing_new: "nothing new", "rien de nouveau";
    check_failed: "failed: {error}", "échec : {error}";
    offline: "Dozy is offline.", "Dozy est hors ligne.";

    // Errors from actions, shown on the update or service page.
    err_service_not_in_docker: "Service not found in Docker.", "Service introuvable dans Docker.";
    err_service_ignored: "Service ignored by the configuration.", "Service ignoré par la configuration.";
    err_no_tag_to_change: "The current image has no tag to change.", "L’image actuelle n’a pas de tag à changer.";
    err_no_newer_known: "No newer version known for {key}.", "Aucune nouvelle version connue pour {key}.";
    err_invalid_tag: "Invalid tag: {tag}", "Tag invalide : {tag}";
    err_already_tag: "The service already uses tag {tag}.", "Le service utilise déjà le tag {tag}.";
    err_compose_declares: "The compose file declares {declared} instead of {expected}.", "Le fichier compose déclare {declared} au lieu de {expected}.";
    err_no_declared_image: "Service with no image declared in the compose file.", "Service sans image déclarée dans le fichier compose.";
    err_pull_failed: "Downloading {image} failed", "Téléchargement de {image} impossible";
    err_read_compose_config: "reading the compose configuration", "lecture de la configuration compose";
    err_current_image: "current image", "image actuelle";
    err_no_update: "no update {id}", "aucune mise à jour {id}";
    err_cannot_roll_back: "update {id} cannot be rolled back (it is {status})", "la mise à jour {id} ne peut pas être annulée (elle est {status})";
    err_no_container: "{key} has no container", "{key} n’a pas de conteneur";
    err_no_longer_runs: "{key} no longer runs that image", "{key} ne roule plus cette image";
    err_previous_gone: "the previous image is gone", "l’ancienne image n’est plus là";
    err_no_service: "no service {key}", "aucun service {key}";
    err_update_is: "update {id} is {status}", "la mise à jour {id} est {status}";
    err_newer_waiting: "a newer update of this service already waits; decide that one instead", "une mise à jour plus récente de ce service attend déjà ; décide celle-là";
    err_service_pinned: "{key} is pinned until {date}; unpin it first", "{key} est épinglé jusqu’au {date} ; retire l’épingle d’abord";
    err_no_pin: "{key} is not pinned", "{key} n’est pas épinglé";
    err_unknown_webhook: "unknown webhook", "webhook inconnu";
    err_not_healthy: "not healthy after 3 minutes: {services}", "pas en santé après 3 minutes : {services}";
    err_not_running: "the service is not running", "le service ne roule pas";
    err_nothing_recorded: "nothing recorded about this service", "rien d’enregistré sur ce service";
    err_check_running: "a check is already running", "une vérification roule déjà";
    err_webhook_waits: "{name}: a newer image waits for its webhook", "{name} : une image plus récente attend son webhook";
    err_webhook_caught_up: "{name}: missed webhook caught up, {outcome}", "{name} : webhook manqué rattrapé, {outcome}";
    err_running_image: "running image", "image en cours";
    err_no_backup_command: "no backup_command configured", "aucun backup_command configuré";
    err_backup_timeout: "the backup did not finish in time", "la sauvegarde n’a pas fini à temps";
    err_backup_exited: "backup exited with {status}: {output}", "la sauvegarde s’est terminée avec {status} : {output}";
    err_backup_command_empty: "backup_command is empty", "backup_command est vide";

    // Compose file editing.
    err_yaml_string: "invalid YAML string", "chaîne YAML invalide";
    err_unclosed_quote: "unclosed quote in the compose file", "guillemet non fermé dans le fichier compose";
    err_unexpected_after_image: "unexpected text after the image in the compose file", "texte inattendu après l’image dans le fichier compose";
    err_no_services_section: "services section not found in the compose file", "section services introuvable dans le fichier compose";
    err_service_twice: "service {service} declared twice in the compose file", "service {service} déclaré deux fois dans le fichier compose";
    err_several_image_keys: "several image keys in service {service}", "plusieurs clés image dans le service {service}";
    err_service_no_image: "service {service} with no image in the compose file", "service {service} sans image dans le fichier compose";
    err_service_no_image_files: "service {service} with no image in the compose files", "service {service} sans image dans les fichiers compose";
    err_invalid_image_ref: "invalid image reference", "référence d’image invalide";
    err_reading: "reading {path}", "lecture de {path}";
    err_writing: "writing {path}", "écriture de {path}";
    err_replacing: "replacing {path}", "remplacement de {path}";
    err_no_compose_file: "no compose file known for this project", "aucun fichier compose connu pour ce projet";
    err_file_declares: "{path} declares {declared} instead of {expected}", "{path} déclare {declared} au lieu de {expected}";
    err_compose_refused: "the compose file was changed but Docker Compose refuses it; putting it back failed: {error}", "le fichier compose a été modifié mais Docker Compose le refuse ; remise en place impossible : {error}";
    err_compose_restored: "the compose file was put back: Docker Compose does not declare {image} for {service}", "le fichier compose a été remis en place : Docker Compose ne déclare pas {image} pour {service}";

    // Summaries and the summarizer.
    rebuild_summary: "Image rebuild: the application stays on {version}, only the packaging changes.", "Reconstruction de l’image : l’application reste en {version}, seul l’emballage change.";
    err_no_summarizer: "no summarizer configured", "aucun résumeur configuré";
    err_model_answered: "the model API answered {status}", "l’API du modèle a répondu {status}";
    err_model_refused: "the model API refused the request", "l’API du modèle a refusé la requête";
    err_plain_http_key: "refusing to send the API key over plain http to a public address", "refus d’envoyer la clé API en http clair à une adresse publique";
    err_opencode_timeout: "opencode did not answer in time", "opencode n’a pas répondu à temps";
    err_opencode_no_text: "opencode returned no text (exit {code})", "opencode n’a retourné aucun texte (sortie {code})";
    err_opencode_tools: "opencode offers tools ({tools}): summarizer disabled", "opencode offre des outils ({tools}) : résumeur désactivé";
    err_opencode_self_test: "tool self-test: opencode never reached the check provider", "auto-test d’outils : opencode n’a jamais atteint le fournisseur de vérification";

    // Configuration validation, shown when saving settings.
    err_bad_duration: "bad duration `{text}`", "durée invalide `{text}`";
    err_bad_duration_unit: "bad duration `{text}`: use s, m, h or d", "durée invalide `{text}` : utilise s, m, h ou d";
    err_probe_http: "probe must be an http address", "probe doit être une adresse http";
    err_unknown_risk: "unknown_risk must be ask, stateful or never", "unknown_risk doit être ask, stateful ou never";
    err_risk_threshold: "risk_threshold must be a number from 1 to 100", "risk_threshold doit être un nombre de 1 à 100";
    err_verification_window: "verification_window must be between 1m and 24h", "verification_window doit être entre 1m et 24h";
    err_planner_max_batch: "planner_max_batch must be a number from 1 to 50", "planner_max_batch doit être un nombre de 1 à 50";
    err_verification_log_errors: "verification_log_errors must be a number from 1 to 1000", "verification_log_errors doit être un nombre de 1 à 1000";
    err_backup_dir_missing: "a service declares `backup` but `backup_dir` is not set", "un service déclare `backup` mais `backup_dir` n’est pas réglé";
    err_checkpoints: "checkpoints must be a non-empty increasing list", "checkpoints doit être une liste croissante non vide";
    err_interval: "interval must be at least 1s", "interval doit être d’au moins 1s";
    err_listen_auth: "a non-loopback listen address requires both auth_header and proxy_secret", "une adresse d’écoute non-loopback exige auth_header et proxy_secret";
    err_model_required: "brain.toml: `model` is required", "brain.toml : `model` est requis";
    err_base_url_required: "brain.toml: `base_url` is required for the openai backend", "brain.toml : `base_url` est requis pour le backend openai";

    // Dozy updating itself: the check notifies, applying waits for approval.
    notify_self_update_title: "Dozy: a new version is available", "Dozy : une nouvelle version est disponible";
    notify_self_update: "Dozy {tag} is out (you run {current}). Nothing was installed: approve it in Settings, or run `dozy self-update`.", "Dozy {tag} est sorti (tu roules {current}). Rien n’a été installé : approuve-le dans les réglages, ou lance `dozy self-update`.";
    self_update_up_to_date: "dozy {version} is up to date", "dozy {version} est à jour";
    self_update_available: "dozy {tag} is available (you run {current}); `dozy self-update` installs it", "dozy {tag} est disponible (tu roules {current}) ; `dozy self-update` l’installe";
    self_update_installed_restart: "dozy {tag} installed; restart Dozy to run it (previous binary kept as dozy.prev)", "dozy {tag} installé ; redémarre Dozy pour le rouler (ancien binaire gardé comme dozy.prev)";
    self_update_installed_healthy: "dozy {tag} installed, service restarted, health check OK (previous binary kept as dozy.prev)", "dozy {tag} installé, service redémarré, health check OK (ancien binaire gardé comme dozy.prev)";
    self_update_rolled_back: "dozy {tag} did not answer its health check; the previous binary was put back", "dozy {tag} n’a pas répondu à son health check ; l’ancien binaire a été remis";
    self_update_checksum_mismatch: "the downloaded binary does not match checksums.txt; refusing", "le binaire téléchargé ne correspond pas à checksums.txt ; refus";
    self_update_no_checksum: "checksums.txt does not list this binary for {tag}; refusing", "checksums.txt ne liste pas ce binaire pour {tag} ; refus";
    self_update_no_asset: "release {tag} has no binary for this machine", "la release {tag} n’a pas de binaire pour cette machine";
    self_update_staged_refused: "the downloaded {tag} binary does not run or reports another version; refusing", "le binaire {tag} téléchargé ne roule pas ou rapporte une autre version ; refus";
    self_update_unsupported_arch: "no Dozy release binary for architecture {arch}", "aucun binaire de release Dozy pour l’architecture {arch}";
    self_update_verifier_failed: "could not start the post-restart health check ({error}); the previous binary was put back and nothing was restarted", "impossible de démarrer la vérification post-redémarrage ({error}) ; l’ancien binaire a été remis et rien n’a redémarré";
    api_self_update_restarting: "New binary installed; Dozy restarts now.", "Nouveau binaire installé ; Dozy redémarre maintenant.";
    api_self_update_manual_restart: "New binary installed; restart Dozy to run it.", "Nouveau binaire installé ; redémarre Dozy pour le rouler.";

    // Command line.
    cli_no_notes: "no notes found", "aucune note trouvée";
    cli_status: "{services} services, {watching} under watch", "{services} services, {watching} sous surveillance";
    cli_answered: "answered in {seconds} s", "répondu en {seconds} s";
    cli_risk_summary: "risk: {risk}\nsummary: {summary}\nquotes: {quotes}", "risque : {risk}\nrésumé : {summary}\ncitations : {quotes}";
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<&str> {
        let mut found = Vec::new();
        let mut rest = text;
        while let Some(open) = rest.find('{') {
            let Some(close) = rest[open..].find('}') else { break };
            found.push(&rest[open + 1..open + close]);
            rest = &rest[open + close + 1..];
        }
        found.sort_unstable();
        found
    }

    #[test]
    fn english_and_french_have_the_same_placeholders_and_no_empty_string() {
        assert!(pairs().len() > 100);
        for (name, en, fr) in pairs() {
            assert!(!en.trim().is_empty() && !fr.trim().is_empty(), "{name} is empty");
            assert_eq!(placeholders(en), placeholders(fr), "{name} placeholders differ");
        }
    }

    #[test]
    fn unknown_languages_fall_back_to_english_and_fill_works() {
        assert_eq!(strings("de").digest_none, EN.digest_none);
        assert_eq!(strings("fr").digest_none, FR.digest_none);
        assert_eq!(fill(EN.digest_failed_title, &[("n", "3".into())]), "Dozy: 3 failures");
        assert_eq!(fill(FR.digest_failed_title, &[("n", "3".into())]), "Dozy : 3 échecs");
    }
}

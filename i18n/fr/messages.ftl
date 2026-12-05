# Traduction de ../en/messages.ftl, sous les mêmes clés.

batch-asking = non exporté : l’exécution { $run } attend qu’une personne réponde à une décision

batch-cancelled = annulé

batch-cannot-create = impossible de créer { $path } : { $error }

batch-cannot-read = impossible de lire { $path } : { $error }

batch-held = non exporté : une étape avant l’export a échoué ou a été annulée

batch-needs-network = batch demande --network FICHIER, ou un nœud auquel se rattacher

batch-no-source = le réseau n’a pas de source

batch-node-refused = le nœud a refusé

batch-node-unreachable = impossible de joindre le nœud à { $address } : { $error }

batch-run-gone = l’exécution { $run } a quitté le nœud

batch-run-paused = non exporté : l’exécution { $run } est en pause

batch-several-ends = le réseau se termine par plusieurs nœuds ({ $names }) : précisez --node NOM

batch-several-sources = le réseau a plusieurs sources ({ $names }) : précisez --source NOM

batch-stopped = arrêté avant d’être écrit : relancer le même lot le termine

batch-vault-attached = --vault avec un nœud déjà lancé ne conserve que les sidecars : il demande --sidecar (le nœud garde ses exécutions dans son propre coffre)

calibrate-auto-no-light = l’image { $image } n’a pas de lumière de prise de vue pour choisir un profil (boîtier { $camera })

calibrate-auto-no-profile = aucun profil de calibration pour le boîtier { $camera } (image { $image })

calibrate-auto-too-far = aucun profil du boîtier { $camera } ne convient à la lumière de l’image { $image } : le plus proche, { $profile }, est à { $distance } en uv (au plus 0,02)

calibrate-bad-image = la prise de vue de la mire n’a aucun pixel ou moins de trois canaux

calibrate-bad-params = calibrate.chart : { $error }

calibrate-bad-profile = le profil de calibration « { $id } » est illisible : { $error }

calibrate-default-cameras = les profils d’un défaut sont tous du boîtier { $camera } ; « { $id } » est de { $other }

calibrate-default-no-camera = effacer le défaut d’un boîtier demande `camera`

calibrate-export-failed = impossible d’écrire { $path } : { $error }

calibrate-import-camera-key = la clé de boîtier « { $key } » ne correspond pas à la marque et au modèle « { $make } { $model } »

calibrate-import-format = le format du profil est { $found } ; ce Helios lit les formats { $expected }

calibrate-import-id = l’identifiant du profil n’est pas une empreinte hexadécimale de 64 chiffres

calibrate-import-illuminant = la chromaticité de la lumière { $x }, { $y } est hors du diagramme

calibrate-import-matrix = la matrice du profil n’est pas une matrice finie et inversible

calibrate-import-not-profile = le fichier n’est pas un profil de calibration Helios

calibrate-import-nothing = calibrate.profiles.import demande `path` ou `file`

calibrate-import-numbers = la correction ou la matrice du boîtier du profil contient des nombres non finis

calibrate-import-refused = le profil est refusé : { $reasons }

calibrate-import-table = la table résiduelle du profil n’est pas une table que ce Helios peut appliquer

calibrate-import-unreadable = le profil est illisible : { $error }

calibrate-import-unreadable-file = impossible de lire { $path } : { $error }

calibrate-load-failed = impossible de lire la prise de vue de la mire : { $error }

calibrate-needs-vault = le nœud n’a pas de coffre : enregistrer et lire des profils en demande un (le lancer avec --vault)

calibrate-no-profile = aucun profil de calibration « { $id } »

calibrate-no-shot = calibrate.chart demande `path` ou `image`, la prise de vue de la mire

calibrate-outside-image = les cases de la mire tombent hors de l’image

calibrate-no-camera-matrix = le boîtier n’a pas de matrice de couleur utilisable pour mesurer le raw

calibrate-raw-graph = le raw n’a pu être développé pour la mesure : { $error }

calibrate-save-needed = une exécution qui écrit demande `save` : c’est le profil qu’elle écrit

calibrate-unknown-chart = aucune mire « { $chart } »

calibrate-unknown-command = aucune commande « { $id } »

calibrate-unknown-image = « { $image } » n’est ni un identifiant d’image ni un fichier connu du coffre

calibrate-unknown-patch = la mire n’a pas de case « { $patch } »

calibrate-no-neutral = la mire n’a pu être résolue à ces coins : aucune case neutre n’est retenue

calibrate-other-camera = le profil est pour le boîtier { $profile }, l’image { $image } vient de { $camera }

calibrate-photo-load-failed = impossible de lire la photo : { $error }

calibrate-too-few-patches = la mire n’a pu être résolue à ces coins : trop peu de cases sont retenues

calibrate-unsolved = la mire n’a pu être mesurée et résolue à ces coins

calibrate-vault-error = le coffre : { $error }

engine-failure-compile = compilation

engine-failure-device-lost = périphérique perdu

engine-failure-dispatch = exécution

engine-failure-other = autre

engine-failure-out-of-memory = mémoire épuisée

engine-failure-timeout = délai dépassé

engine-gpu-fell-back = { $module } a été calculé sur le CPU : sa version GPU a échoué ({ $failure } : { $reason }).

engine-gpu-lost = Le GPU ({ $gpu }) a échoué ({ $failure } : { $reason }) et n’a pas pu être redémarré ({ $why }) ; la suite de cette session est calculée sur le CPU.

engine-gpu-lost-recovered = Le GPU ({ $gpu }) a échoué ({ $failure } : { $reason }) ; il a été redémarré et le rendu rejoué.

export-cancelled = annulé

export-channels = impossible d’exporter une image à { $channels } canaux

export-folder-failed = impossible de créer le dossier { $folder } : { $error }

export-encode-failed = impossible d’encoder l’image : { $error }

export-no-format = aucun format pour { $path }

export-not-a-file = { $path } n’est pas un chemin de fichier

export-not-a-mask = un masque a un canal, pas { $channels }

export-png-bits = le PNG a 8 ou 16 bits, pas { $bits }

export-write-failed = impossible d’écrire { $path } : { $error }

gui-about-description = Un framework de traitement d’image client/serveur, pensé d’abord pour l’IA.

gui-account-add = Ajouter un compte…

gui-account-another = Utiliser un autre compte…

gui-account-choose = Choisir des photos…

gui-account-connected = connecté

gui-account-connecting = connexion…

gui-account-disconnect = Déconnecter

gui-account-disconnect-explain = Helios demande au service de révoquer son accès, oublie les clés et jetons de ce compte sur cet ordinateur et retire le compte. Ce qui a été importé reste.

gui-account-disconnect-forget = Déconnecter et oublier ses sources

gui-account-disconnect-forget-explain = Helios demande au service de révoquer son accès, oublie les clés et jetons de ce compte sur cet ordinateur, retire le compte et oublie ces sources : { $sources }. Ce qui a été importé reste.

gui-account-disconnect-keep = Déconnecter, garder ses sources

gui-account-disconnect-keep-explain = Helios demande au service de révoquer son accès et oublie les clés et jetons de ce compte sur cet ordinateur. Ces sources restent, non connectées, jusqu'à ce que vous le reconnectiez : { $sources }.

gui-account-disconnect-title = Déconnecter { $account } ?

gui-account-identity-missing = Reconnectez pour voir le compte

gui-account-manage = Gérer les comptes…

gui-account-menu = Compte

gui-account-needs-attention = à vérifier

gui-account-needs-reconnecting = à reconnecter

gui-account-never-used = Jamais

gui-account-not-connected = non connecté

gui-account-reconnect = Reconnecter

gui-account-status-connecting = Connexion en cours

gui-account-status-not-connected = Non connecté

gui-account-status-ok = OK

gui-account-status-reconnect = À reconnecter

gui-account-status-refused = Accès refusé

gui-backup-card-safe = { $card } peut être formatée : chaque photo a ses sauvegardes

gui-boot-gpu = Ouverture du périphérique graphique

gui-boot-interface = Construction de l’interface

gui-boot-library-read = Lecture de la bibliothèque

gui-boot-plugins = Lecture des plugins

gui-caches-clear = Vider

gui-caches-clear-all = Vider les caches

gui-caches-clear-all-ask = Les vignettes sont relues depuis les fichiers et les images recalculées à l'affichage : plus lent pendant un moment. Les photos, les retouches et le catalogue ne sont pas touchés.

gui-caches-clear-all-title = Vider tous les caches ?

gui-caches-none = Aucun cache ne contient encore rien.

gui-caches-size = { $size }, { $entries } entrées

gui-caches-size-of = { $size } sur { $budget }, { $entries } entrées
gui-caches-size-shown = { $size } : { $shown } affichées, { $prefetched } lues d’avance

gui-caches-tier-disk = sur disque

gui-caches-tier-ram = en mémoire

gui-caches-tier-vram = en mémoire vidéo

gui-caches-total = Les caches occupent { $size }

gui-caches-use = Utilisé

gui-caption-decisions = Décisions en attente

gui-caption-decisions-count = { $count ->
    [one] { $count } suggestion de piles en attente de réponse
   *[other] { $count } suggestions de piles en attente de réponse
}

gui-caption-jobs = Afficher les tâches

gui-caption-profile = Profil utilisé : { $name }

gui-choose-about = { $service } s'ouvre dans votre navigateur. Choisissez vos photos, appuyez sur OK, puis revenez ici.

gui-choose-chosen = Les photos choisies s'affichent au milieu : cochez celles à importer, puis appuyez sur Importer.

gui-choose-closed = La page { $service } s'est fermée. Ouvrez-la à nouveau pour choisir vos photos.

gui-choose-connect = Connecter { $service }

gui-choose-connecting = Connectez-vous dans votre navigateur, puis revenez ici.

gui-choose-copy-link = Copier le lien



gui-choose-identity = Reconnectez-vous une fois pour voir de quel compte il s'agit.


gui-choose-more-hint = Rouvre la page : les photos choisies là-bas s'ajoutent à celles-ci

gui-choose-more-short = En choisir d'autres…



gui-choose-not-connected = Ce compte n'est pas connecté.

gui-choose-not-open = La page ne s'est pas ouverte ?

gui-choose-nothing = Aucune photo n'a été choisie.

gui-choose-open-again = L'ouvrir à nouveau

gui-choose-opening = Ouverture de { $service }…

gui-choose-photos = Choisir des photos dans { $service }…

gui-choose-reconnect = Reconnecter { $account }

gui-choose-refused = ▲ { $service } ne laisse plus Helios lire ce compte.

gui-choose-refused-why = Cela arrive quand l'accès a été retiré dans les réglages du compte chez { $service }, ou quand l'accès donné à Helios a expiré.

gui-choose-signed-in = { $service } montre les photos du compte auquel votre navigateur est connecté : { $account }.

gui-choose-try-again = Réessayer

gui-choose-unreachable = Impossible de joindre { $service } : { $why }

gui-choose-waiting = Choisissez vos photos dans le navigateur, appuyez sur OK, puis revenez ici.

gui-confirmed-by-policy = { $verb } : confirmé par la règle

gui-connect-browser = Connectez-vous dans votre navigateur, puis revenez ici.

gui-connect-cancel = Annuler

gui-connect-close = Fermer

gui-connect-copy-link = Copier le lien

gui-connect-done = { $account } est connecté.

gui-connect-failed = Non connecté : { $why }

gui-connect-link = Adresse de la page

gui-connect-link-hint = L'adresse de la page, à coller dans votre navigateur s'il ne l'a pas ouverte.

gui-connect-next = Connecter

gui-connect-open-again = Ouvrir à nouveau

gui-connect-secret-refused = Un secret est saisi par la personne, jamais donné par un agent

gui-connect-title = Connecter { $source }

gui-connect-working = Connexion…

gui-copied = copié { $text }

gui-copied-files = { $count ->
    [one] fichier copié
   *[other] { $count } fichiers copiés
}

gui-copied-files-missing = { $count ->
    [one] fichier copié
   *[other] { $count } fichiers copiés
} ; images sans fichier laissées de côté : { $missing }

gui-copied-image = image copiée ({ $width } × { $height })

gui-copy-image-failed = l’image n’a pas été copiée : { $error }

gui-decisions-accept = Accepter

gui-decisions-accept-above = Accepter les { $count } au-dessus de { $percent } %

gui-decisions-answer = Répondre…

gui-decisions-cancel = Annuler

gui-decisions-confidence = Confiance : { $percent } %

gui-decisions-conflict = { $what } : { $winner } sur { $winner_node }, { $other } sur { $other_node }

gui-decisions-conflict-album = Album

gui-decisions-conflict-copyright = Copyright

gui-decisions-conflict-creator = Auteur

gui-decisions-conflict-description = Description

gui-decisions-conflict-group = Garder la plus récente pour les { $count } conflits « { $what } »

gui-decisions-conflict-keep = Garder { $value } ({ $node })

gui-decisions-conflict-keep-other-hint = Réécrite comme une nouvelle modification, que chaque nœud reprend ensuite

gui-decisions-conflict-keep-winner-hint = La modification la plus récente, gardée sauf si vous choisissez l’autre

gui-decisions-conflict-labels = Étiquettes de couleur

gui-decisions-conflict-node = Placement du nœud

gui-decisions-conflict-none = aucune

gui-decisions-conflict-picked = Retenue

gui-decisions-conflict-rating = Note

gui-decisions-conflict-rejected = Rejetée

gui-decisions-conflict-rotation = Rotation

gui-decisions-conflict-rule = Règle de sauvegarde

gui-decisions-conflict-stack = Pile

gui-decisions-conflict-support = Stockage

gui-decisions-conflict-tags = Mots-clés

gui-decisions-conflict-title = Titre

gui-decisions-correct = Corriger…

gui-decisions-correct-hint = Modifier la proposition avant de l’enregistrer

gui-decisions-count = { $count ->
    [one] { $count } décision en attente
   *[other] { $count } décisions en attente
}

gui-decisions-mode-assisted = { $node } : un modèle propose, vous tranchez

gui-decisions-mode-full-ai = { $node } : décidé par un modèle, vous pouvez répondre à sa place

gui-decisions-mode-human = { $node } : c’est vous qui répondez

gui-decisions-none = Aucune décision n’attend de réponse

gui-decisions-other-options = { $count ->
    [one] { $count } autre option
   *[other] { $count } autres options
}

gui-decisions-proposal = { $model } propose :

gui-decisions-remote = { $node } attend une réponse

gui-decisions-remote-accept-hint = Répondu sur ce nœud, s’il l’autorise à celui-ci

gui-decisions-remote-refused = Refusé : { $why }

gui-decisions-record = Enregistrer

gui-decisions-threshold-hint = À quel point le modèle doit être sûr pour que sa proposition soit acceptée

gui-decisions-waiting-model = En attente du modèle

gui-decisions-why = Pourquoi : { $why }

gui-display-screen-auto = Auto (ce que dit le système)

gui-edit-does-not-fit = Une partie de la retouche enregistrée ne correspond pas à ce réseau : { $part }

gui-edit-not-saved = La retouche n’a pas été enregistrée : { $error }

gui-editor-card = Carte ou appareil photo

gui-editor-params = Paramètres

gui-editor-params-refused = Un paramètre ne correspond pas à ce que le connecteur accepte : { $why }

gui-editor-save = Enregistrer la source

gui-editor-title = Modifier la source

gui-end-changes = Enregistrement de vos modifications

gui-end-interface = Enregistrement des réglages de l’interface

gui-end-jobs = Vérification des tâches en cours

gui-end-node = Demande d’arrêt au nœud de la bibliothèque

gui-end-node-waiting = En attente de : { $what }

gui-end-unsaved = Vérification des retouches non enregistrées

gui-end-client = Déconnexion du nœud de la bibliothèque

gui-end-host-step = { $step } (fenêtre)

gui-last-quit-cut = La dernière fermeture a été écourtée : { $what }

gui-gesture-in-progress = { $gesture } est en cours

gui-graph-add-macro = Macros › { $name }

gui-graph-label = Le réseau de l’espace de travail

gui-graph-no-workspace = Aucun espace de travail n’est ouvert : son réseau s’affiche ici.

gui-graph-state-cached = en cache

gui-graph-state-done = fait

gui-graph-state-failed = échec

gui-graph-state-idle = inactif

gui-graph-state-pending = en attente

gui-graph-state-running = en cours

gui-graph-state-stale = périmé

gui-graph-wires = Liaisons

gui-graph-wires-curves = Courbes

gui-calibration-default-applied = Profil de calibration « { $name } » appliqué : le défaut de { $camera }

gui-calibration-default-none = Aucun profil de calibration appliqué : { $reason }

gui-calibration-header-about = { $camera }, { $light }, qualité { $quality }

gui-calibration-header-choose = Profil de calibration

gui-calibration-header-empty = Aucun profil de calibration pour ce boîtier pour l’instant

gui-calibration-header-gone = Profil { $id } (absent de la bibliothèque)

gui-calibration-header-none = Aucun profil

gui-calibrate-after = Delta E après : moyenne { $mean }, max { $max }

gui-calibrate-as-default = Utiliser comme défaut pour ce boîtier

gui-calibrate-before = Delta E avant : moyenne { $mean }, max { $max }

gui-calibrate-clipped = Écrêtés, laissés de côté : { $patches }

gui-calibrate-corner = Coin de la mire { $n }

gui-calibrate-corner-tip = Glisser sur le centre de la pastille du coin

gui-calibrate-corners-undo = Remettre le coin

gui-calibrate-default-set = Défaut du boîtier défini

gui-calibrate-deleted = Profil supprimé

gui-calibrate-export-folder = Exporter dans le dossier

gui-calibrate-exported = Exporté dans { $path }

gui-calibrate-import = Importer le profil

gui-calibrate-import-file = Fichier de profil à importer

gui-calibrate-imported = Profil importé

gui-calibrate-is-default = Le défaut du boîtier

gui-calibrate-light = Lumière : { $kelvin } K

gui-calibrate-name = Nom du profil

gui-calibrate-no-shot = Ouvrir une photo d’une mire ColorChecker pour faire un profil

gui-calibrate-open-shot = Ouvrir

gui-calibrate-orientation = Mire vue tournée de { $turns } quarts de tour

gui-calibrate-patches = Pastilles

gui-calibrate-profiles = Profils

gui-calibrate-profiles-none = Aucun profil de calibration pour l’instant

gui-calibrate-quality = Qualité : { $quality }

gui-calibrate-report = Rapport

gui-calibrate-report-none = Placer les quatre coins sur les centres des pastilles des coins

gui-calibrate-residual-after = Delta E avec la table : moyenne { $mean }, max { $max }

gui-calibrate-residual-dropped = Table résiduelle : écartée

gui-calibrate-residual-held-out = Delta E hors ajustement : { $without } sans la table, { $with } avec

gui-calibrate-residual-kept = Table résiduelle : gardée

gui-calibrate-save = Enregistrer le profil

gui-calibrate-save-heading = Faire un profil

gui-calibrate-saved = Profil « { $name } » enregistré

gui-calibrate-shot = Photo de la mire

gui-calibrate-title = Calibrer les couleurs du boîtier

gui-calibrate-working = En attente de la bibliothèque…

gui-calibrate-worst = Pastilles les plus éloignées : { $patches }

gui-calibration-header-make = Faire un profil…

gui-graph-wires-orthogonal = Orthogonales

gui-graph-wires-straight = Droites

gui-history-batch = { $label } ({ $count } valeurs)

gui-history-edit = { $what } { $value }
gui-history-calibration-apply = Appliquer le profil de calibration « { $name } »
gui-history-calibration-default = Définir le défaut de calibration de { $name }
gui-history-calibration-delete = Supprimer le profil de calibration « { $name } »
gui-history-calibration-off = Désactiver le profil de calibration
gui-history-calibration-save = Enregistrer le profil de calibration « { $name } »
gui-history-calibration-import = Importer le profil de calibration « { $name } »
gui-history-import = Importer { $count } photos
gui-history-workshop-run = Atelier « { $name } » sur { $count } photos
gui-history-agent-batch = Agent : { $count } commandes
gui-history-user-batch = { $count } commandes
gui-history-album-new = Nouvel album « { $name } »
gui-history-album-rename = Renommer l’album « { $name } »
gui-history-album-delete = Supprimer l’album « { $name } »
gui-history-album-add = Ajouter { $count } photos à « { $name } »
gui-history-album-remove = Retirer { $count } photos de « { $name } »
gui-history-album-new-smart = Nouvel album dynamique « { $name } »
gui-history-set-new = Nouvel ensemble d’albums « { $name } »
gui-history-album-move = Déplacer « { $name } » dans un ensemble
gui-history-album-move-out = Sortir « { $name } » de son ensemble
gui-history-library-remove = Retirer { $count } photos de la bibliothèque

gui-history-library-undoing = Annulation de « { $step } »…

gui-history-rotate-left = Rotation à gauche de { $count } photos
gui-history-rotate-right = Rotation à droite de { $count } photos
gui-history-rotate-reset = Réinitialiser la rotation de { $count } photos
gui-history-quick-add = Ajouter { $count } photos à la collection rapide
gui-history-quick-remove = Retirer { $count } photos de la collection rapide
gui-history-quick-clear = Vider la collection rapide
gui-history-quick-save = Enregistrer la collection rapide sous « { $name } »
gui-history-quick-add-named = Ajouter { $count } photos à la collection rapide « { $name } »
gui-history-quick-remove-named = Retirer { $count } photos de la collection rapide « { $name } »
gui-history-quick-move = Déplacer { $count } photos vers la collection rapide
gui-history-quick-move-named = Déplacer { $count } photos vers la collection rapide « { $name } »
gui-history-quick-clear-named = Vider la collection rapide « { $name } »
gui-history-quick-new = Nouvelle collection rapide « { $name } »
gui-history-quick-rename-first = Renommer la collection rapide
gui-history-quick-rename = Renommer la collection rapide « { $name } »
gui-history-quick-delete = Supprimer la collection rapide « { $name } »
gui-history-quick-target-first = Faire de la collection rapide la cible
gui-history-quick-target = Faire de « { $name } » la cible
gui-history-album-rules = Modifier les règles de « { $name } »

gui-history-camera-look-default = Modifier le rendu boîtier par défaut de { $name }

gui-history-camera-look-fit = Ajuster le rendu boîtier au JPEG de l’appareil

gui-history-preview-applied = appliqué

gui-history-preview-bypassed = contourné

gui-history-preview-param = { $label } ({ $node })

gui-history-snapshot-restored = « { $name } » restauré

gui-history-undo = Annuler

gui-import-apply = Appliquer pendant l’importation

gui-import-apply-blue = Bleu

gui-import-apply-green = Vert

gui-import-apply-keywords = Mots-clés

gui-import-apply-keywords-help = Ajoutés à chaque photo importée, séparés par des virgules

gui-import-apply-label = Étiquette

gui-import-apply-none = Aucune

gui-import-apply-purple = Violet
gui-import-apply-template = Modèle de métadonnées

gui-import-apply-rating = Note

gui-import-apply-red = Rouge

gui-import-apply-yellow = Jaune

gui-import-backup-copies = { $copies } copies : { $disks }

gui-import-backup-days = { $disk } (pas vu depuis { $days } jours)

gui-import-backup-never = { $disk } (jamais vu)

gui-import-backup-no-disk = aucun disque pour elles pour l’instant

gui-import-backup-none = Aucune sauvegarde configurée :

gui-import-backup-one = 1 copie : { $disks }

gui-import-backup-one-day = { $disk } (pas vu depuis 1 jour)

gui-import-backup-plugged = { $disk } (branché)

gui-import-backup-storage = Stockage…

gui-import-backup-today = { $disk } (vu aujourd’hui)

gui-import-backup-unusable = { $disk } (branché, ne peut pas recevoir de copies)

gui-import-browse = Parcourir

gui-import-browse-collections = Albums

gui-import-browse-every-folder = Tous les dossiers

gui-import-browse-folder = Toutes les photos

gui-import-browse-not-listed = Helios ne liste pas encore ici les photos de cette source.

gui-import-browse-picker = Choisir dans la page du service

gui-import-browse-timeline = Par date

gui-import-browse-tree = Arborescence

gui-import-include = Inclure

gui-import-include-all = Toutes les photos

gui-import-include-at-least = Au moins

gui-import-include-at-most = Au plus

gui-import-include-day-help = Un jour au format AAAA-MM-JJ, d’après la date du fichier

gui-import-include-delete = Supprimer le filtre

gui-import-include-filter = Filtre

gui-import-include-from = Du

gui-import-include-jpeg = JPEG

gui-import-include-names = Noms

gui-import-include-names-help = Motifs de noms de fichiers, séparés par des virgules : * n’importe quel texte, ? un caractère

gui-import-include-new-only = Nouvelles photos seulement

gui-import-include-other = Autres

gui-import-include-raw = Raw

gui-import-include-save = Enregistrer

gui-import-include-save-as = Enregistrer le filtre sous…

gui-import-include-to = Au

gui-import-include-video = Vidéo

gui-import-window-edit-source = Modifier la source…

gui-import-window-forget-source = Oublier cette source

gui-import-window-forget-source-hint = La retire de cette colonne, avec son nom et ses choix ; les photos et la bibliothèque ne sont pas touchées

gui-import-auto = Importer automatiquement

gui-import-auto-off = Non

gui-import-auto-plugged = À l’insertion

gui-import-auto-new-files = Quand de nouveaux fichiers apparaissent

gui-import-auto-started = Import automatique depuis { $source } : { $files } fichiers

gui-import-auto-failed = Import automatique depuis { $source } : { $error }

gui-import-window-services = Services

gui-job-backup-done = Sauvegarde terminée

gui-job-backup-failed = Échec de la sauvegarde

gui-job-batch-done = Lot terminé

gui-job-batch-failed = Échec du lot

gui-job-export-done = Export terminé

gui-job-export-failed = Échec de l’export

gui-job-health-done = Bilan de santé terminé

gui-job-health-failed = Échec du bilan de santé

gui-job-import-done = Import terminé

gui-job-import-failed = Échec de l’import

gui-job-other-done = Tâche terminée

gui-job-other-failed = Échec de la tâche
gui-jobs-added = Ajoutées
gui-jobs-attempts = Tentatives
gui-jobs-by-agent = Un agent
gui-jobs-by-cli = La ligne de commande
gui-jobs-by-node = Automatique
gui-jobs-by-user = Vous
gui-jobs-clear = Effacer les terminées
gui-jobs-detail = Détail de la tâche
gui-jobs-elapsed = Écoulé
gui-jobs-filter-kind = Type affiché
gui-jobs-filter-state = État affiché
gui-jobs-folder = Dossier
gui-jobs-import-record = Historique des importations
gui-jobs-items-done = Faits
gui-jobs-open-folder = Ouvrir le dossier
gui-jobs-items-failed = En échec
gui-jobs-kind = Type
gui-jobs-kind-all = Tous les types
gui-jobs-left = Temps restant
gui-jobs-console = Console

gui-jobs-log = Journal
gui-jobs-none-selected = Aucune tâche sélectionnée
gui-jobs-show-library = Afficher dans la Bibliothèque
gui-jobs-skipped = Ignorées
gui-jobs-source = Source
gui-jobs-started = Début
gui-jobs-started-by = Lancée par
gui-jobs-state = État

gui-jobs-goes-on = Reprise à
gui-jobs-state-all = Tous les états
gui-jobs-state-done = Terminée
gui-jobs-state-failed = En échec ou annulée
gui-jobs-state-running = En cours
gui-jobs-step = Maintenant
gui-jobs-title = Tâches
gui-jobs-unchanged = Déjà présentes
gui-jobs-window = Activité

gui-keys-from-template = modèle

gui-layout-not-saved = La disposition n’a pas été enregistrée : { $error }

gui-library-badge-backed-up = sauvegardée

gui-library-badge-backup-short = sauvegarde incomplète

gui-library-badge-backup-unverified = non vérifiée

gui-library-badge-edited = modifiée

gui-library-badge-no-backup = sans sauvegarde

gui-library-culling-strip = Bandeau de tri
gui-settings-updates = Mises à jour

gui-status-update = Helios { $latest } est sorti (celui-ci est en { $running }) : Aide > Rechercher des mises à jour

gui-status-update-show = Voir comment mettre à jour

gui-update-ago-days = il y a { $count } jours

gui-update-ago-hours = il y a { $count } heures

gui-update-ago-minutes = il y a { $count } minutes

gui-update-ago-now = à l’instant

gui-update-ahead = Cette version est plus récente que la dernière publiée

gui-update-ask = Mettre à jour en { $version }

gui-update-ask-how = Comment mettre à jour

gui-update-ask-reason = Helios { $version } est sorti ; celui-ci est en { $running }.

gui-update-available = Helios { $version } est sorti

gui-update-checking = Vérification…

gui-update-could-not-check = Vérification impossible : { $why }

gui-update-file = le fichier à télécharger

gui-update-how-appimage = Téléchargez { $file }, vérifiez son SHA-256 et mettez-le à la place de cette AppImage.

gui-update-how-commands = Lancez ces lignes dans un terminal, dans l’ordre. Helios ne les lance jamais lui-même.

gui-update-how-link = Téléchargez ce fichier, vérifiez son SHA-256 et utilisez-le à la place de cette copie.

gui-update-never = jamais

gui-update-not-yet = Pas encore vérifié

gui-update-nothing-to-do = Rien à faire

gui-update-page = la page de la version

gui-update-pending = Helios { $version } est sorti ; ses fichiers pour ce paquet sont encore en cours de publication

gui-update-recreate = Recréez ensuite le conteneur à partir de la nouvelle image.

gui-update-sha256 = son SHA-256

gui-update-sums = les sommes de contrôle de la version, pour vérifier les fichiers

gui-update-unreadable = Vérification impossible : la dernière version publiée n’a pas de numéro

gui-update-up-to-date = À jour

gui-updates-about = Helios peut demander à GitHub si une version plus récente est sortie. Il n’envoie rien sur vous ni sur cet ordinateur, et ne télécharge ni n’installe jamais rien : il dit comment mettre à jour cette copie.

gui-updates-check-now = Vérifier maintenant

gui-updates-checked = Dernière vérification

gui-updates-copy = Copier

gui-updates-how = Comment mettre à jour

gui-updates-how-this = Pour cette copie

gui-updates-latest = Dernière version

gui-updates-notes = Dernière version

gui-updates-running = Cette version

gui-updates-state = État

gui-updates-whats-new = Nouveautés

gui-view-culling-strip = Bandeau de tri

gui-library-not-removed = Les photos n’ont pas été retirées de la bibliothèque : { $error }
gui-library-not-duplicated = Les photos n’ont pas été dupliquées : { $error }
gui-library-not-rotated = Les photos n’ont pas été tournées : { $error }
gui-library-not-saved = Non enregistré, la bibliothèque montre ce qui a été enregistré en dernier : { $error }

gui-look-fit-selection-done = Rendu boîtier de { $camera } ajusté sur { $fitted } photos sur { $photos } : Delta E { $held } (par défaut { $baseline })

gui-look-fit-selection-job = Ajuster un rendu boîtier sur { $count } photos

gui-look-fit-selection-none = Aucun rendu boîtier ajusté : { $reasons }

gui-look-header-chart = Moitié couleur désactivée : le profil de calibration décide des couleurs

gui-look-header-compare = Comparer au JPEG de l’appareil

gui-look-header-compare-about = Affiche le JPEG intégré de l’appareil à gauche de la séparation et le rendu à sa droite ; faites glisser la séparation pour la déplacer

gui-look-header-compare-no-jpeg = Aucun JPEG de l’appareil à comparer : le raw n’en contient pas

gui-look-header-compare-not-raw = Aucun JPEG de l’appareil à comparer : la photo n’est pas un raw

gui-look-header-default-clear = Effacer le défaut

gui-look-header-default-in-use = Le rendu par défaut de { $camera } : ses raws sont importés avec lui

gui-look-header-default-other = { $camera } a un autre rendu par défaut : ses raws sont importés avec celui-là

gui-look-header-default-save = Enregistrer comme défaut du boîtier

gui-look-header-default-save-about = Les raws de { $camera } importés désormais partent de ce rendu boîtier ; les photos déjà dans la bibliothèque gardent le leur

gui-look-header-fit = Ajuster au JPEG de l’appareil

gui-look-header-fit-about = Ajuste une matrice, une table teinte et saturation et des courbes de tons au JPEG intégré de l’appareil, vérifiés sur des pixels qui n’ont pas servi à l’ajustement

gui-look-header-fitted = Ajusté au JPEG de l’appareil : Delta E { $held } (par défaut { $baseline })

gui-look-header-none = Pas encore ajusté : le rendu part du JPEG de l’appareil lui-même

gui-look-header-presets = Préréglages

gui-look-header-refit = Réajuster

gui-look-header-refused = Non ajusté : { $reason }

gui-look-header-switch = Rendu boîtier

gui-look-preset-camera = Rendu boîtier

gui-look-preset-camera-about = Le rendu par défaut du boîtier, ou un rendu ajusté au JPEG de l’appareil quand le boîtier n’en a pas

gui-mask-display = Afficher le masque

gui-mask-display-grey = le masque seul en gris

gui-mask-display-hint = Afficher { $mask } sur l’image, actuellement { $mode }. Ce bouton, M quand l’image a le focus et la palette alternent une superposition colorée, le masque seul en gris, et désactivé.

gui-mask-display-off = désactivé

gui-mask-display-overlay = une superposition colorée

gui-masks-add = Ajouter…

gui-masks-add-hint = Ajouter une forme ou un membre paramétrique au groupe sélectionné. L’image ayant le focus : C un cercle, E une ellipse, G un dégradé, P un chemin.

gui-masks-beside-refinement = rien ne va à côté d’un affinage : déposez sur un membre ou dans un groupe

gui-masks-empty = Le masque est vide : { $module } s’applique partout. Ajoutez une forme ou un membre paramétrique pour le limiter.

gui-masks-gesture-ctrl = Ctrl : déplacement fin

gui-masks-gesture-reset = double-clic : réinitialiser

gui-masks-gesture-shift-angle = Maj : aligner l’angle par pas de 15°

gui-masks-gesture-shift-axes = Maj : le long des axes et des diagonales

gui-masks-gesture-wheel = molette : ajuster

gui-masks-group-full = le groupe « { $group } » contient déjà { $count } membres

gui-masks-group-locked = le groupe « { $group } » est verrouillé : ses membres restent

gui-masks-hide = Masquer { $name } : son opacité éteinte

gui-masks-into-itself = un groupe ne peut pas aller en lui-même

gui-masks-invert = Inverser

gui-masks-invert-hint = Inverser le membre sélectionné : il couvre alors tout sauf ce qu’il couvrait (pour le masque du module, tout le masque)

gui-masks-lock = Verrouiller { $name } contre les déplacements et les modifications

gui-masks-locked = « { $name } » est verrouillé

gui-masks-menu-add-circle = Cercle

gui-masks-menu-add-ellipse = Ellipse

gui-masks-menu-add-gradient = Dégradé

gui-masks-menu-add-parametric = Paramétrique

gui-masks-menu-add-path = Chemin

gui-masks-menu-delete = Retirer du masque

gui-masks-menu-invert = Inverser

gui-masks-menu-lock = Verrouiller ou déverrouiller

gui-masks-menu-opacity = Opacité éteinte ou à fond

gui-masks-menu-rename = Renommer…

gui-masks-none = Aucun masque : le module sélectionné n’est pas masqué

gui-masks-not-a-group = « { $name } » n’est pas un groupe : seul un groupe accueille des membres

gui-masks-nothing-beside-root = rien ne va à côté du masque du module : déposez dedans

gui-masks-of = Masque de { $module }

gui-masks-one-at-a-time = les membres se déplacent un par un

gui-masks-op-difference = soustraire du premier

gui-masks-op-exclusion = exclure

gui-masks-op-maximum = union

gui-masks-op-minimum = intersection

gui-masks-op-product = multiplier

gui-masks-op-screen = union douce

gui-masks-op-sum = ajouter

gui-masks-opacity = Opacité

gui-masks-opacity-hint = Éteindre l’opacité du membre sélectionné, ou la remettre à fond (l’œil de sa ligne fait de même)

gui-masks-operator-hint = { $effect } : comment les membres se combinent, dans l’ordre des ports (l’opérateur { $operator })

gui-masks-refine-blur = flou

gui-masks-refine-feather = fondu

gui-masks-refine-levels = niveaux

gui-masks-refinement-stays = « { $name } » reste avec ce qu’il affine

gui-masks-root-stays = le masque du module reste la racine

gui-masks-row-hidden = masqué

gui-masks-row-inverted = inversé

gui-masks-row-not-inverted = non inversé

gui-masks-row-opacity = opacité { $percent } %

gui-masks-show = Afficher { $name } : son opacité à fond

gui-masks-take-out = Retirer

gui-masks-take-out-group = Retirer le groupe { $name } du masque ?

gui-masks-take-out-group-detail = Ses membres partent avec lui, et le retrait n’est pas encore une étape d’annulation.

gui-masks-take-out-hint = Retirer le membre sélectionné du masque (Suppr, l’arbre ayant le focus). Pas encore une étape d’annulation.

gui-masks-take-out-verb = Retirer

gui-masks-tree-hint = F2 renomme la ligne sélectionnée. Glissez une ligne pour la réordonner ou la mettre dans un groupe. Clic droit sur une ligne pour son menu : il ne supprime jamais rien.

gui-masks-unlock = Déverrouiller { $name }

gui-modules-bypass = Contourner

gui-modules-bypass-hint = Contourner { $node } : l’image est rendue comme s’il était absent, ses paramètres gardés ({ $key })

gui-modules-changed = { $node } n’est plus à ses valeurs par défaut

gui-modules-none = Aucun module : ouvrez une image pour voir les modules de son réseau

gui-modules-none-in-scope = Aucun module du sous-espace de travail { $name } dans le réseau de l’image

gui-modules-restore-hint = Rétablir { $node } : l’image le rend de nouveau ({ $key })

gui-new-workspace-created = espace de travail { $path } créé depuis { $template }

gui-new-workspace-directory = dossier

gui-new-workspace-form-title = Nouvel espace de travail : { $template }

gui-new-workspace-template = modèle

gui-new-workspace-title = Nouvel espace de travail depuis un modèle

gui-new-workspace-unknown = aucun modèle { $id }

gui-new-workspace-verb = Créer

gui-no-dialogs = aucune boîte de dialogue pour montrer ceci

gui-notice-report = Rapport de bogue

gui-notice-command-hint = Copiez les détails dans un rapport de bogue si l’échec se répète ; le panneau Journal dit ce qui l’a précédé.

gui-notice-failed = Un problème est survenu

gui-notice-no-details = Aucun échec dont montrer les détails

gui-open-workspace-directory = dossier

gui-open-workspace-title = Ouvrir un espace de travail

gui-open-workspace-verb = Ouvrir

gui-opening = ouverture de { $path }

gui-param-module-reset = Réinitialiser

gui-params-hide-values = Masquer les valeurs

gui-params-no-members = aucun membre pour l’instant

gui-params-none = Aucun paramètre : rien n’est affiché pour l’instant

gui-params-points = { $count } points

gui-params-port-hint = Port { $port } du groupe ; le panneau Masques le modifie sur la ligne de { $member }

gui-params-port-member = { $member } : { $value }

gui-params-show-values = Afficher les valeurs

gui-params-values = { $count } valeurs

gui-pick-choose-folder = Choisir le dossier de la bibliothèque

gui-picture-loading-develop = Chargement de l’image en pleine résolution : développement { $done }/{ $total }

gui-picture-loading-download = Chargement de l’image en pleine résolution : téléchargement { $percent } %

gui-picture-loading-full = Chargement de l’image en pleine résolution…
gui-photo-op-rotate = Rotation
gui-photo-op-marks = Marques
gui-photo-op-remove = Retirer de la bibliothèque
gui-photo-op-restore = Remettre
gui-photo-op-duplicate = Dupliquer
gui-photo-op-version = Version
gui-photo-op-stack = Pile
gui-photo-op-pair = Paire RAW+JPEG
gui-photo-op-save-metadata = Enregistrer les métadonnées dans les fichiers
gui-photo-op-files = Renommer ou déplacer
gui-photo-op-trash = Mettre à la corbeille
gui-photo-op-look-fit = Ajuster le rendu de l’appareil
gui-photo-op-export = Exporter
gui-photo-op-other = { $id }
gui-photo-op-writing-catalogue = { $what } : écriture dans le catalogue…
gui-photo-op-writing-files = { $what } : écriture des fichiers…
gui-photo-op-failed = { $what } : échec, { $reason }

gui-pointer-choice-close = Fermer l’avis du profil de pointeur

gui-pointer-choice-darktable = Utiliser ceux de darktable

gui-pointer-choice-keep = Garder le style Photoshop

gui-pointer-choice-text = Reprendre les habitudes de souris et de molette de darktable : la molette change le curseur sous le pointeur et zoome l’image. Ce choix se change plus tard dans les Réglages (profil de pointeur).

gui-pointer-choice-title = Vous venez de darktable ?

gui-policy-ask = les confirmations sont de nouveau demandées

gui-policy-yes = les confirmations sont acceptées par la règle

gui-profile-applied = profil { $name } appliqué

gui-profile-exported = profil exporté vers { $path }

gui-profile-import-changes = profil { $name } : { $count } changements ; profile.import.apply pour les appliquer

gui-profile-keys-changed = profil { $name } : { $count } raccourcis changés

gui-profile-keys-conflict = profil { $name } : raccourcis en conflit : { $keys }

gui-profile-keys-error = profil { $name } : raccourcis : { $error }

gui-profile-keys-skipped = profil { $name } : raccourcis ignorés : { $keys }

gui-profile-layout-error = profil { $name } : disposition : { $error }

gui-profile-variants = profil { $name } : { $count } valeurs venant de variantes : { $variants }

gui-promise-cancel = Annuler

gui-promise-cancelled = Annulé

gui-promise-cancelling = Annulation…

gui-promise-counts = { $done } sur { $total }

gui-promise-done = Terminé

gui-promise-failed = Échec : { $reason }

gui-promise-pending = En attente de démarrage

gui-promise-retry = Réessayer

gui-promise-resume = Reprendre

gui-promise-paused-quota = En pause : le service demande d’attendre

gui-promise-paused-sign-in = En pause : le service a refusé la connexion
gui-promise-paused-asked = En pause
gui-promise-pause = Mettre en pause

gui-promise-so-far = { $done } jusqu’ici

gui-quick-open-image = image

gui-quick-open-module = module { $module }

gui-quick-open-source = source

gui-quick-open-subworkspace = sous-espace de travail

gui-quick-open-title = Aller à un module, un sous-espace de travail, une image ou un espace de travail
gui-recent-filters-title = Filtres récents
gui-recent-filters-pinned = épinglé
gui-recent-filters-recent = récent
gui-recent-filters-smart = album dynamique
gui-recent-filters-none = Aucun filtre récent pour l’instant : les filtres utilisés dans la bibliothèque sont listés ici

gui-quick-open-workspace = espace de travail { $path }

gui-recording-saved = enregistrement sauvé dans { $path }

gui-recording-stopped = enregistrement arrêté : { $error }

gui-reset-about = Réinitialiser Helios comme à son premier lancement : ses réglages, espaces de travail, catalogue, caches et journaux sont mis de côté dans un dossier de sauvegarde daté (les caches sont supprimés). Les photos et leurs fichiers annexes ne sont jamais touchés, où qu’ils soient.

gui-reset-cancel = Abandonner la réinitialisation ?

gui-reset-cancel-verb = Abandonner

gui-reset-confirm-about = Prenez d’abord un instantané du catalogue si vous voulez pouvoir retrouver vos notes, étiquettes et retouches. Puis tapez le mot : Helios quitte et redémarre.

gui-reset-dropped = Réinitialisation annulée : Helios n’a pas quitté, rien n’a donc été réinitialisé. Confirmez à nouveau pour réinitialiser.

gui-reset-fate-backup = déplacé dans le dossier de sauvegarde

gui-reset-fate-remove = supprimé

gui-reset-goes = Ce qui part

gui-reset-open = Réinitialiser Helios…

gui-reset-refused = Une réinitialisation n’est pas possible ici : { $why }

gui-reset-scope = Réinitialiser

gui-reset-scope-caches = Les caches seulement : vignettes et aperçus sont refaits

gui-reset-scope-everything = Tout : le prochain lancement est un premier lancement

gui-reset-scope-settings = Les réglages seulement : la bibliothèque reste

gui-reset-snapshot = Prendre d’abord un instantané du catalogue

gui-reset-stays = Restent intacts : vos { $count } photos et leurs fichiers annexes (dossiers : { $folders }), et les disques de sauvegarde.

gui-reset-stays-title = Ce qui reste

gui-reset-step-confirm = Confirmer

gui-reset-step-scope = Quoi réinitialiser

gui-reset-summary = { $count } emplacements sont supprimés.

gui-reset-summary-backup = { $count } emplacements partent : déplacés dans un dossier helios-reset daté à côté du dossier de données, pour qu’une réinitialisation puisse être défaite à la main ; les caches sont supprimés.

gui-reset-type = Tapez { $word } pour confirmer

gui-reset-verb = Réinitialiser et redémarrer

gui-reset-what-cache = Caches

gui-reset-what-config = Réglages et espaces de travail (dossier de configuration)

gui-reset-what-data = Bibliothèque par défaut, ses instantanés et sa carte des images (dossier de données)

gui-reset-what-library = Catalogue de la bibliothèque

gui-reset-what-state = Journaux et rapports de plantage

gui-reset-what-thumbnails = Vignettes

gui-reset-wizard = Réinitialiser Helios

gui-reset-wizard-about = Helios quitte, met ses propres dossiers de côté et redémarre. Les photos ne sont jamais touchées.

gui-reset-word-wrong = Tapez { $word } exactement

gui-scene-saved = viewport.scene sauvé dans { $path }

gui-scopes-blue = Bleu

gui-scopes-green = Vert

gui-scopes-histogram = Histogramme

gui-scopes-no-image = Pas encore d’image

gui-scopes-parade = Parade

gui-scopes-red = Rouge

gui-scopes-stops = Diaphs

gui-scopes-waveform = Forme d’onde

gui-settings-account-last-used = Dernière utilisation

gui-settings-account-name = Compte

gui-settings-account-rename = Nom

gui-settings-account-rename-help = Le nom de ce compte dans Helios ; l'adresse avec laquelle il s'est connecté reste à côté.

gui-settings-account-service = Service

gui-settings-account-source = Source

gui-settings-account-status = État

gui-settings-account-used-by = Utilisé par

gui-settings-account-why = Pourquoi

gui-settings-accounts = Comptes

gui-settings-accounts-about = Les comptes depuis lesquels Helios importe. Leurs clés et jetons restent dans le trousseau de cet ordinateur ; la bibliothèque ne garde que leurs noms.

gui-settings-accounts-add = Ajouter un compte

gui-settings-accounts-no-service = Aucun service avec des comptes n'est installé.

gui-settings-accounts-none = Aucun compte pour l'instant : ajoutez-en un ci-dessous.

gui-snapshot-failed = capture échouée : { $error }

gui-snapshot-unreadable = L’instantané « { $name } » ne peut pas être lu : { $error }

gui-snapshot-saved = { $target } capturé dans { $path }

gui-snapshots-not-saved = Les instantanés n’ont pas été enregistrés : { $error }

gui-splash-closing = Fermeture de Helios…

gui-splash-quit-now = Quitter maintenant

gui-splash-starting = Démarrage de Helios…

gui-splash-still-working = Toujours en cours…

gui-status-culled = { $picked ->
    [one] { $picked } retenue
   *[other] { $picked } retenues
}, { $rejected ->
    [one] { $rejected } rejetée
   *[other] { $rejected } rejetées
}

gui-status-data-profile = Profil « { $name } » : ses propres réglages, disposition, caches, journaux et bibliothèque, pas les habituels

gui-status-decisions = { $count ->
    [one] { $count } décision attend une réponse
   *[other] { $count } décisions attendent une réponse
}

gui-status-decisions-show = Afficher les décisions

gui-status-edit-compare = Avant et après

gui-status-edit-reset-all = Tout réinitialiser

gui-status-edited = Modifiée

gui-status-edited-detail = Cette photo est modifiée : ses modules ne sont plus à leurs valeurs par défaut

gui-status-history = Historique

gui-status-history-detail = { $count ->
    [one] { $count } étape à annuler
   *[other] { $count } étapes à annuler
}

gui-status-history-redo = Rétablir

gui-status-history-undo = Annuler

gui-status-images = { $count ->
    [one] { $count } image
   *[other] { $count } images
}

gui-status-original = Originale

gui-status-original-detail = Cette photo est telle qu’elle est arrivée : aucun module n’a changé

gui-status-zoom = Zoom

gui-status-zoom-fill = Remplir

gui-status-zoom-fit = Ajuster

gui-storage-backup-destination = reçoit des copies

gui-studio-save-as = Enregistrer la disposition du Studio sous…

gui-studio-save-title = Enregistrer la disposition du Studio

gui-studio-save-verb = Enregistrer la disposition

gui-studio-suggested = Disposition du Studio { $n }

gui-subworkspace-gone = Le sous-espace de travail { $id } n’existe plus : retour là où il avait été ouvert

gui-template-keys-error = modèle { $name } : raccourcis : { $error }

gui-theme-exported = thème exporté vers { $path }

gui-theme-problem = thème { $name } : { $problem }

gui-theme-unknown = thème { $name } : pas de thème « { $name } » : { $default } est utilisé à la place

gui-vault-unreadable = Impossible de lire la bibliothèque : { $error }

gui-window-frame-error = cadre de la fenêtre : { $error }

gui-library-file = { $size } · modifié le { $day }

gui-param-default = { $path } · par défaut { $value }

gui-param-held = { $label } : maintenu à { $value }

gui-param-hint = Glisser pour changer ({ $fine } plus fin, { $coarse } plus grand), flèches pour avancer d’un pas, { $wheel } ; double clic pour réinitialiser ; Entrée pour saisir une valeur ou une expression (x est la valeur)

gui-param-hint-wheel-focused = la molette une fois le focus pris

gui-param-hint-wheel-focused-or = la molette une fois le focus pris ou avec { $keys }

gui-param-hint-wheel-over = la molette au survol

gui-param-past-range = { $label } : au-delà de sa plage habituelle

gui-param-picker = Prélever { $label } dans l’image

gui-size-bytes = { $size } o

gui-size-gib = { $size } Gio

gui-size-kib = { $size } Kio

gui-size-mib = { $size } Mio

gui-wizard-account = Compte
gui-wizard-account-settings = Réglages du compte

gui-wizard-add = Ajouter la source

gui-wizard-back = Retour

gui-wizard-choose = Choisir…

gui-import-window-add-button = Ajouter…

gui-import-window-add-hint = Ajouter une source : un dossier, une carte, un compte…

gui-import-window-no-folders = Aucun dossier pour l’instant

gui-import-window-no-services = Aucun compte pour l’instant

gui-wizard-copied = Les photos de cette source sont toujours copiées dans la Bibliothèque : elle ne peut pas les ajouter là où elles sont.

gui-wizard-customise = Personnaliser…

gui-wizard-customise-help = Ouvre les profils d’import : modifiez celui-ci ou créez-en un ; le profil laissé sélectionné est celui de cette source

gui-wizard-how = Comment ses photos sont importées : un profil d’import. Vous pourrez le changer plus tard dans la colonne Détail.

gui-wizard-no-volume = Insérez une carte ou branchez un appareil photo : il apparaît ici dès qu’il est monté.

gui-wizard-volume = Laquelle ?

gui-wizard-folder = Dossier

gui-wizard-kind = De quel type de source s’agit-il ?

gui-wizard-name = Nom de la source

gui-wizard-name-help = Son nom dans la colonne Sources

gui-wizard-next = Suivant

gui-wizard-no-account = Aucun compte pour l’instant

gui-wizard-no-folder = Aucun dossier à cet endroit

gui-wizard-no-library = Ouvrez d’abord une bibliothèque : les comptes y sont conservés

gui-wizard-sign-in = Se connecter à un compte…
gui-wizard-account-has-source = Ce compte a déjà une source, { $source } : une source par compte suffit.
gui-wizard-open-source = Ouvrir cette source
gui-settings-volume-sources = Sources d’import

gui-settings-volume-space = Espace

gui-settings-volume-state = État

gui-settings-volumes = Volumes

gui-settings-volumes-none = Aucun volume connu pour l’instant : branchez un disque.

gui-settings-volumes-seen = Volumes

gui-settings-workbench = Plan de travail

gui-settings-workers = Tâches

gui-wizard-title = Ajouter une source

gui-workspace-description = description

gui-workspace-edit-title = Modifier l’espace de travail

gui-workspace-edit-verb = Enregistrer

gui-workspace-icon = icône

gui-workspace-import-next = Examiner

gui-workspace-import-none = aucune partie choisie

gui-workspace-import-parts = Parties à ajouter depuis { $source }

gui-workspace-import-review = Ajouter depuis { $source } : { $changes } changements, { $conflicts } à trancher

gui-workspace-import-title = Ajouter depuis un espace de travail ou un modèle

gui-workspace-import-verb = Ajouter

gui-workspace-library-advance = le tri avance après chaque marque

gui-workspace-library-duplicates = doublons exacts

gui-workspace-library-placement = emplacement

gui-workspace-library-query = s’ouvre sur (comme une recherche : flag:pick rating:3)

gui-workspace-library-rename = renommer les copies en

gui-workspace-library-source = source d’import

gui-workspace-library-stacks = proposer des piles après un import

gui-workspace-library-title = La photothèque de l’espace de travail

gui-workspace-name = nom

gui-workspace-not-saved = L’espace de travail n’a pas été enregistré : { $error }

gui-workspace-reload-failed = Les fichiers de l’espace de travail ont changé hors de Helios et n’ont pas pu être lus : { $error }

gui-workspace-reloaded = Les fichiers de l’espace de travail ont changé hors de Helios : { $parts } rechargé(s)

gui-workspace-reloaded-both = Les fichiers de l’espace de travail ont changé hors de Helios pendant que vous le modifiiez aussi : { $both } repris des fichiers (Édition > Annuler rend votre version)

gui-workspace-template-ask = demander à la création : { $name }

gui-workspace-template-description-fr = description en français

gui-workspace-template-id = identifiant du modèle

gui-workspace-template-keys = avec ses raccourcis

gui-workspace-template-library = avec ses réglages de photothèque

gui-workspace-template-name-fr = nom en français

gui-workspace-template-overwrite = remplacer un modèle de cet identifiant

gui-workspace-template-saved = modèle { $name } enregistré dans { $path }

gui-workspace-template-stripped = Jamais gardé : { $what }

gui-workspace-template-title = Enregistrer comme modèle

gui-workspace-template-toolbox = avec ses outils

gui-workspace-template-version = version

health-fix-gpu-docs = Comment choisir le GPU

health-fix-plugin-disable = Le désactiver

health-fix-plugin-folder = Ouvrir son dossier

health-fix-plugin-grant = Autoriser { $capability }

health-fix-plugin-update = Le mettre à jour : ouvrir son dossier

health-fix-snapshot-now = Prendre un instantané du catalogue maintenant
health-fix-catalogue-restore = Restaurer le dernier instantané

health-fix-snapshots-folder = Ouvrir le dossier des instantanés

health-gpu-adapter = Le GPU

health-gpu-cpu = Helios calcule sur le processeur

health-gpu-cpu-detail = { $hardware } est présent mais n’a pas été ouvert : { $why }

health-gpu-kernel-cpu = { $module } se replie sur le processeur

health-gpu-kernel-cpu-detail = Son noyau GPU ne compile pas sur { $adapter } : { $error }

health-gpu-kernels = Noyaux GPU

health-gpu-kernels-ok = Tous les noyaux GPU compilent ({ $count })

health-gpu-kernels-ok-detail = Sur { $adapter }

health-gpu-none-detail = Aucun GPU trouvé.

health-gpu-ok = Helios calcule sur { $adapter }

health-gpu-ok-detail = { $used }

health-gpu-software = Helios calcule sur un adaptateur logiciel, { $adapter }

health-gpu-software-detail = { $used } tourne sur le processeur alors que { $hardware } est présent : choisissez le GPU dans les réglages.

health-plugin-crashed = { $plugin } ne démarre pas

health-plugin-crashed-detail = { $why }. Journal : { $log }

health-plugin-disabled = { $plugin } est désactivé

health-plugin-disabled-detail = Journal : { $log }

health-plugin-not-granted = { $plugin } attend une autorisation

health-plugin-not-granted-detail = Il lui faut { $capability } avant de démarrer.

health-plugin-ok = { $plugin } répond

health-plugin-ok-detail = Version { $version }, dans { $dir }

health-plugin-unsupported = { $plugin } ne convient pas à cet Helios

health-plugin-unsupported-detail = { $problems }. Mettez-le à jour.

health-plugin-unused = { $plugin } n’est pas encore utilisé

health-plugin-unused-detail = Il demandera { $capability } quand une source l’utilisera pour la première fois.

health-plugins = Extensions

health-snapshots = Instantanés du catalogue

health-snapshots-broken = Le dernier instantané du catalogue ne peut pas être restauré
health-catalogue-damaged = Le catalogue est absent ou endommagé
health-catalogue-damaged-detail = { $why }

health-snapshots-file-detail = { $file }, vieux de { $days } jours

health-snapshots-first = Pas encore d’instantané du catalogue

health-snapshots-first-detail = Helios prend le premier quelques minutes après son démarrage, puis selon son calendrier.

health-snapshots-none-yet = Pas encore d’instantanés du catalogue

health-snapshots-none-yet-detail = Helios ne prend pas encore d’instantanés du catalogue ; les sauvegardes gardent les photos.

health-snapshots-ok = Le dernier instantané du catalogue est récent et restaurable

health-snapshots-old = Le dernier instantané du catalogue a { $days } jours

health-snapshots-unverified = Aucun instantané du catalogue n’est encore vérifié

health-snapshots-unverified-detail = { $count } instantanés, aucun relu encore : un nouveau est vérifié dès qu’il est pris.

look-default-bad-params = les paramètres { $node } du rendu : { $error }

look-default-no-camera = le rendu par défaut d’un boîtier demande `camera`

look-default-not-fitted = aucun rendu boîtier ajusté à garder : ajustez-en d’abord un au JPEG de l’appareil

look-default-what = donnez un seul de `look`, `image` ou `clear`

look-fit-cancelled = l’ajustement du rendu boîtier a été annulé : rien n’a été écrit

look-mixed-cameras = les photos viennent de { $count } boîtiers ({ $cameras }) : un rendu boîtier s’ajuste sur les photos d’un seul boîtier ; sélectionnez les photos d’un boîtier

node-batch-only = le point d’accès des lots ne répond qu’à load-source, export, cancel, job.cancel, batch_start, batch_end, aux requêtes workflow.*, à library.import, à settings.layer.*, à commands.list et à command.run

node-boot-vault = Ouverture de la bibliothèque

node-command-debug-only = seul le point d’accès de contrôle de débogage l’exécute (helios-node --control, versions de débogage)

node-command-needs-vault = le nœud ne garde aucun coffre : lancez-le avec --vault

node-command-needs-window = aucune fenêtre du bureau ne tient cet espace de travail

node-command-origin = `{ $origin }` n’est pas une origine : user, cli, control, midi, agent:NOM, script:NOM ou remote:NOM

node-command-params = `{ $id }` a refusé ses paramètres : { $error }

node-command-unknown = aucune commande `{ $id }`

node-edit-not-saved = fait, mais la retouche n’a pas été enregistrée : { $error }

node-end-backups = Arrêt des sauvegardes

node-end-exports = Arrêt des exports

node-end-health = Arrêt du bilan de santé

node-end-jobs = Arrêt des tâches de fond

node-end-jobs-waiting = Attente de la fin de { $count } tâches en cours

node-end-links = Arrêt des échanges avec les autres nœuds

node-end-map = Arrêt de la carte des images

node-end-mirror = Enregistrement de l’avancement des tâches

node-end-vault = Enregistrement et fermeture de la bibliothèque

node-job-unknown = la tâche { $job } est inconnue ou déjà terminée

node-load-refused = impossible de charger l’image : { $error }

node-no-extent = `{ $name }` n’a pas d’étendue : donnez une région

node-no-node = aucun nœud nommé `{ $name }`

node-no-settings = le nœud ne garde aucun réglage : lancez-le avec --vault

node-no-vault = le nœud n’a pas de coffre où importer : lancez-le avec --vault

node-param-refused = impossible de régler { $node }.{ $param } : { $error }

node-path-not-absolute = { $path } : donnez un chemin absolu, le nœud ne sait pas où vous êtes

node-source-refused = `{ $name }` ne peut pas prendre l’image : { $error }

photo-no-layer = Ce nœud n’a pas de couche d’accès aux photos : aucune photo ne peut être lue

photo-on-node-not-fetched = Sur { $node }, pas encore récupérée

photo-reason-awaiting = Sur { $node } : sa vignette vient de là-bas

photo-reason-awaiting-elsewhere = Sur un autre nœud : sa vignette vient de là-bas

photo-reason-coming = Récupération depuis { $from }…

photo-reason-coming-elsewhere = Sur un autre nœud : récupération de son image…

photo-reason-coming-percent = Récupération depuis { $from }… { $percent } %

photo-reason-fetch-failed = Impossible de la récupérer depuis { $driver } : { $detail }

photo-reason-fetch-failed-unnamed = Impossible de la récupérer : { $detail }

photo-reason-no-copy = Aucune copie connue de cette photo

photo-reason-no-preview = Ce fichier ne contient aucune image à montrer

photo-reason-node-offline = Sur { $node }, hors ligne

photo-reason-node-offline-since = Sur { $node }, hors ligne depuis { $time }

photo-reason-queued = En attente de son tour

photo-reason-signed-out = { $connector } : déconnecté

photo-reason-unreadable = Son fichier est illisible : { $detail }

photo-reason-volume-unknown = Sur un disque qui n’est pas branché

photo-reason-volume-unplugged = Sur { $volume }, débranché

report-anomalies-none = Aucune anomalie de dossier.

report-anomaly-empty = vide sur le disque

report-anomaly-missing = n’est plus sur le disque

report-anomaly-other = { $kind }

report-anomaly-two-volumes = compté sous deux volumes : { $volumes }

report-anomaly-unbound = compté sous aucun volume et sous { $volumes }

report-anomaly-unbound-scanning = pas encore lié à un volume ({ $volumes }) : une analyse est en cours

report-backup-destination = * une destination de la stratégie

report-backup-none = Aucune stratégie de sauvegarde n’est définie : chaque photo n’a que sa copie dans la photothèque, et un disque mort la perd.

report-backup-none-hint = Astuce : définissez-en une dans l’application Réglages (Sauvegarde › Stratégie), ou avec la commande `storage.strategy.set`.

report-backup-off-site = { $copies }, dont une hors site

report-backup-or = ou

report-backup-strategy = Stratégie { $name } : { $copies } copies vérifiées par photo en plus de celle de la photothèque

report-backup-totals = { $photos } photos : { $below } sous leur minimum, { $minimum } à leur minimum, { $target } à leur objectif

report-class-normal = normal

report-class-protected = protégé

report-class-temporary = temporaire

report-class-unsafe = non sûr

report-col-anomaly = Anomalie

report-col-backups = Sauvegardes

report-col-card = Carte

report-col-class = Classe

report-col-copies = Copies

report-col-counter = Compteur

report-col-culling = Tri

report-col-default = Gardée par défaut

report-col-error = Erreur

report-col-example = Exemple

report-col-field = Champ

report-col-file-type = Type de fichier

report-col-folder = Dossier

report-col-group = Groupe

report-col-kind = Type

report-col-known-node = Nœud connu

report-col-last = Dernière

report-col-last-seen = Vu pour la dernière fois

report-col-master = Maître

report-col-meaning = Sens

report-col-minimum = Minimum

report-col-node = Nœud

report-col-other = Autre côté

report-col-path = Chemin

report-col-photos = Photos

report-col-reason = Raison

report-col-rule = Règle

report-col-running = En cours

report-col-safe = Formatable sans risque

report-col-short = Manquantes

report-col-size = Taille

report-col-state = État

report-col-support = Support

report-col-target = Objectif

report-col-verified = Vérifiées

report-col-volume = Volume

report-col-when = Quand

report-col-where = Où

report-col-why = Raison

report-conflicts-none = Aucun conflit en attente.

report-conflicts-waiting = { $n } conflits en attente : chacun garde la dernière écriture, sauf si l’autre côté est choisi

report-counter-candidates = nouveaux ou modifiés, à lire

report-counter-duplicates = doublons exacts laissés de côté

report-counter-failed = fichiers en échec

report-counter-folders = dossiers déclarés parcourus

report-counter-hashed = lus et hachés (second passage)

report-counter-imported = importés, ou nouvel emplacement d’une photo

report-counter-known = connus par leur stat, non lus

report-counter-seen = fichiers listés (premier passage)

report-counter-settling = encore en écriture, laissés pour plus tard

report-counter-unchanged = lus, tels que la bibliothèque les a

report-counter-unreadable = dossiers non listés

report-duplicate-cross = entre nœuds

report-duplicate-local = local

report-duplicate-renamed = renommé

report-duplicates-cross = Entre nœuds : { $groups } { $groups ->
        [one] groupe
       *[other] groupes
    }, { $extra } { $extra ->
        [one] copie
       *[other] copies
    } sur d’autres nœuds ({ $bytes }), des sauvegardes, pas un problème en soi

report-duplicates-local = Dans ce nœud : { $groups } { $groups ->
        [one] groupe
       *[other] groupes
    }, { $extra } { $extra ->
        [one] copie
       *[other] copies
    } en trop, { $bytes } à récupérer

report-duplicates-none = Aucun doublon exact.

report-duplicates-renamed = { $n } { $n ->
        [one] renommé
       *[other] renommés
    } : le même contenu sous un autre nom

report-folders-place = { $node } / { $volume } : { $photos } photos

report-line-backup = la stratégie de sauvegarde en vigueur, les photos à qui il manque des copies par nœud et par volume, les copies sur chaque disque et quand il a été vu, les cartes formatables sans risque

report-line-conflicts = les conflits de réplication en attente : les deux valeurs avec leur nœud et leur date, et celle gardée par défaut

report-line-duplicates = les doublons exacts dans ce nœud (--local) et entre nœuds (--cross), les octets à récupérer, les paires renommées

report-line-folders = l’arborescence des dossiers par nœud et volume avec leurs nombres, et ses anomalies

report-line-offline = les photos que ce nœud ne peut pas lire, groupées par raison : volume débranché, nœud hors ligne, fichier manquant, seulement sur un autre nœud

report-line-scan = l’état et les compteurs de l’analyse des dossiers, et les fichiers en échec avec leurs raisons

report-line-summary = photos par nœud, volume et type de fichier ; présentes ou hors ligne ; la dernière analyse ; l’état du tri

report-line-unreadable = les fichiers qui n’ont pas pu être lus ou décodés : chemin, nœud, erreur et date

report-master = maître

report-more = … et { $n } de plus

report-no = non

report-no-volume = aucun volume

report-node-last-seen = { $node }, vu pour la dernière fois le { $when }

report-none = nommez un rapport : { $known }

report-offline-missing = fichier manquant sur le disque

report-offline-node = nœud hors ligne

report-offline-none = Chaque photo a une copie que ce nœud peut lire.

report-offline-remote = seulement sur un autre nœud

report-offline-totals = { $photos } { $photos ->
        [one] photo
       *[other] photos
    } que ce nœud ne peut pas lire : { $missing } { $missing ->
        [one] manquante
       *[other] manquantes
    }, { $unplugged } sur un volume débranché, { $node } sur un nœud hors ligne, { $remote } seulement sur un autre nœud

report-offline-unplugged = volume débranché

report-remote-places = ses emplacements

report-scan-ended = Analyse : la dernière s’est terminée le { $when }, { $imported } importées, { $failed } en échec

report-scan-live = Pendant la lecture d’un dossier, les compteurs du premier passage sont complets une fois le dossier listé ; ceux du second passage augmentent fichier par fichier.

report-scan-never = Analyse : aucune depuis le démarrage du nœud

report-scan-none = Analyse : ce nœud n’a pas d’analyse de dossiers

report-scan-running = Analyse : en cours, { $seen } fichiers vus, { $hashed } lus jusqu’ici

report-scan-terms = { $scans } analyses depuis le démarrage du nœud ; dossiers : { $folders }

report-summary-photos = { $total } photos : { $present } { $present ->
        [one] présente
       *[other] présentes
    }, { $offline } hors ligne, { $missing } { $missing ->
        [one] manquante
       *[other] manquantes
    }

report-this-node = ce nœud

report-unknown = rapport inconnu « { $name } » : les rapports sont { $known }

report-unread = non lu : { $command } : { $error }

report-unreadable-count = { $n } fichiers ou dossiers n’ont pas pu être lus ou décodés

report-unreadable-none = Chaque fichier rencontré par les scans a pu être lu.

report-unreadable-running = ce scan

report-yes = oui

resolve-failed = { $node } : { $reason }

resolve-not-asked = { $node } n’a pas été demandé : { $reason }

resolve-refused = { $node } : le modèle n’a pas répondu ({ $reason })

workflow-newer-format = l’exécution `{ $run }` a été conservée par un Helios plus récent : elle ne peut pas être traitée ici

workflow-no-item = l’exécution `{ $run }` n’a pas d’élément `{ $item }`

workflow-no-items = une exécution demande au moins un élément

workflow-image-no-vault = { $image } : une photo de la bibliothèque demande le coffre du nœud (le lancer avec --vault)

workflow-image-not-at-hand = { $image } : aucune copie de cette photo de la bibliothèque n’est à portée de main

workflow-no-node = l’exécution `{ $run }` ne passe pas par une file à `{ $node }`

workflow-no-run = aucune exécution `{ $run }`

workflow-other-network = l’exécution `{ $run }` a été soumise à un autre réseau ({ $why }) : elle ne peut pas être traitée ici

workflow-run-at-work = l’exécution `{ $run }` est encore en cours : laissez-la finir, ou annulez-la, avant de l’oublier

workflow-run-elsewhere = l’exécution `{ $run }` est traitée par un autre nœud ({ $owner })

xmp-blend-details = le seuil de détails du masque

xmp-blend-feathering = l’adoucissement du masque

xmp-blend-mode = le mode de fusion { $mode }

xmp-blend-parametric = un masque paramétrique

xmp-blend-raster = un masque raster

xmp-blend-space = une fusion dans l’espace de couleur { $space }

xmp-mask-empty-group = le groupe de masques { $id } est vide

xmp-mask-lost = le masque perdrait { $what }

xmp-mask-missing = un groupe de masques renvoie à la forme { $id }, absente de l’historique

xmp-mask-size = des points de forme de { $bytes } octets, { $expected } attendus

xmp-mask-too-deep = des groupes de masques imbriqués trop profond

xmp-mask-too-many-points = une forme de { $count } points, { $max } au plus

xmp-mask-unknown-type = un type de forme inconnu ({ $kind })

xmp-mask-unsupported = une forme { $form }, que Helios ne dessine pas encore

xmp-mask-version = version de masques { $version } non prise en charge (lit 4 à 7)

xmp-not-applied = { $count ->
    [one] { $count } élément d’historique sur { $items } non appliqué, conservé pour plus tard : { $groups }
   *[other] { $count } éléments d’historique sur { $items } non appliqués, conservés pour plus tard : { $groups }
}

xmp-not-applied-group = { $labels } ({ $reason })

xmp-not-applied-and-substituted = { $not_applied } ; { $substituted }

xmp-substituted = { $count ->
    [one] { $count } élément appliqué avec un mode de remplacement : { $items }
   *[other] { $count } éléments appliqués avec un mode de remplacement : { $items }
}

xmp-substituted-item = { $label } ({ $to } à la place de { $from })

xmp-reason-blend = fusion non prise en charge : { $what }

xmp-reason-blending = fusion non prise en charge

xmp-reason-extra-instance = une seconde instance d’un module à instance unique

xmp-reason-mask = masque dessiné non pris en charge : { $why }

xmp-reason-mask-without-image = un masque dessiné, lu sans son image

xmp-reason-unknown-blend-version = paramètres de fusion v{ $version } non pris en charge

xmp-reason-unknown-module = pas de module Helios

xmp-reason-unreadable = illisible : { $error }

xmp-reason-unsupported-part = pas encore pris en charge : { $part }

xmp-reason-unsupported-version = version non prise en charge (lit { $known })

gui-library-view-link = Sélection suivie

gui-library-view-link-own = Sa propre sélection

gui-library-view-link-focus = Suivre le focus

gui-library-view-link-main = Suivre la vue principale

gui-library-view-link-view = Suivre la vue { $n }

gui-library-view-link-fell-back = Suivre le focus (la vue suivie a été fermée)
gui-library-auto-advance-tip = Avance automatique : après une note, un drapeau ou un rejet au clavier, passer à la photo suivante

gui-library-chip = { $field } { $op } { $value }

gui-library-chip-not = pas { $terms }

gui-library-chip-or = ou

gui-library-chip-range = { $low } et { $high }

gui-library-chip-rules = règles ({ $count })

gui-library-suggest-key = { $label } — { $key }:

gui-library-compare-add = Ajouter à la comparaison

gui-library-compare-leave = Retour à la grille

gui-library-compare-leave-tip = Quitter la comparaison, retour à la grille (C ou Échap)

gui-library-count = { $shown } sur { $total }

gui-library-column-flag = Drapeau

gui-library-column-iso = ISO

gui-library-column-labels = Étiquettes

gui-library-column-modified = Modifiée

gui-library-column-path = Chemin

gui-library-column-thumb = Vignette

gui-library-column-thumb-of = Vignette de { $name }

gui-library-column-type = Type

gui-library-pane-second = Second volet
gui-library-companion-closed = Sa vue de la Bibliothèque est fermée
gui-library-companion-none = Liée à aucune vue de la Bibliothèque
gui-library-facet-rating = Note
gui-library-facet-label = Étiquette
gui-library-facet-flag = Marque
gui-library-facet-camera = Appareil
gui-library-facet-lens = Objectif
gui-library-facet-type = Type
gui-library-facet-presence = Présence
gui-library-facet-backup = Sauvegarde
gui-library-facet-cull = Qualité
gui-library-cull-sharp = nette
gui-library-cull-soft = floue
gui-library-cull-clipped = écrêtée
gui-library-cull-unmeasured = non mesurée
gui-library-badge-soft = floue
gui-library-badge-blown = hautes lumières brûlées

gui-library-badge-changed-outside = modifiée ailleurs

gui-library-badge-crushed = ombres bouchées
gui-library-sort-focus = Netteté
gui-library-folders = Dossiers
gui-library-all-photos = Toutes les photos
gui-library-scope-album = Album : { $name }
gui-library-scope-folder = Dossier : { $path }
gui-library-scope-import = Import : { $line }
gui-library-scope-set = { $count } photos affichées seules
gui-library-folders-elsewhere = Autres dossiers
gui-library-volume-offline-line = Hors ligne, vu pour la dernière fois le { $date }
gui-library-volume-unnamed = Disque sans nom
gui-library-node-this = Cet ordinateur
gui-library-node-this-tip = Les photos des disques de cet ordinateur
gui-library-node-unnamed = Nœud sans nom
gui-library-node-online = { $node } : joignable
gui-library-folder-show = Afficher dans le gestionnaire de fichiers
gui-library-folder-scan = Analyser ce dossier
gui-library-folder-import = Importer les nouvelles photos d’ici
gui-library-albums = Albums
gui-library-albums-none = Aucun album pour l’instant
gui-library-quick = Collection rapide
gui-library-quick-tip = B ajoute les photos sélectionnées ou les retire
gui-library-quick-toggle = Ajouter ou retirer les photos sélectionnées
gui-library-remove = Retirer de la bibliothèque
gui-library-rotate-left = Rotation à gauche
gui-library-duplicate = Dupliquer
gui-library-duplicate-original = Dupliquer l’original
gui-library-badge-versions = versions
gui-library-remove-version = Supprimer la version…
gui-library-versions-strip = Versions
gui-library-version-copy = Copie
gui-library-version-not-changed = Les versions de la photo n’ont pas été changées : { $error }
gui-library-version-cell = { $name }, version { $number }
gui-version-remove-title = Supprimer la version { $number } ?
gui-version-remove-detail = Cette copie de la photo et les développements qu’elle seule contient quittent la bibliothèque ; le fichier et les autres versions restent. Annuler la ramène.
gui-version-remove-verb = Supprimer la version
gui-history-version-remove = Supprimer une version
gui-history-version-switch = Changer de version
gui-library-stack-group = Grouper en pile
gui-library-stack-ungroup = Dégrouper
gui-library-stack-top = Placer en haut de la pile
gui-library-stack-not-changed = La pile n’a pas été changée : { $error }
gui-history-stack-group = Grouper { $count } photos en pile
gui-history-stack-ungroup = Dégrouper
gui-history-stack-top = Placer en haut de la pile
gui-library-pair-files = Apparier les fichiers RAW+JPEG
gui-library-unpair-files = Séparer les fichiers
gui-library-pair-not-changed = Les fichiers n’ont été ni appariés ni séparés : { $error }
gui-library-pair-conflicts = { $pairs } paires réunies en une photo ; { $count } marques différentes ont gardé celles du RAW
gui-history-pair-files = Apparier { $count } fichiers RAW+JPEG
gui-history-unpair-files = Séparer les fichiers
health-raw-jpeg-pairs = Paires RAW+JPEG
health-raw-jpeg-pairs-some = { $count } paires RAW+JPEG sont montrées comme deux photos
health-raw-jpeg-pairs-detail = Apparier fait de chacune une photo à deux fichiers : le RAW garde ses marques là où les deux en ont, les libellés, mots-clés et albums sont réunis. Une seule étape d’annulation.
health-fix-pair-files = Les apparier
gui-library-rotate-right = Rotation à droite
gui-library-rotate-reset = Réinitialiser la rotation
gui-library-save-metadata = Enregistrer les métadonnées dans les fichiers
gui-library-trash = Mettre à la corbeille…
gui-library-delete-rejected = Supprimer les rejetées…
gui-trash-title = Mettre { $count } photos à la corbeille ?
gui-trash-rejected-title = Supprimer { $count } photos rejetées ?
gui-trash-verb = Mettre à la corbeille
gui-trash-library-detail = Elles quittent la bibliothèque pour sa corbeille, d’où elles peuvent être restaurées. Toutes les copies restent jusqu’à ce que la corbeille soit vidée ou manque de place ; alors toutes les copies, sur tous les nœuds, sont supprimées.
gui-trash-library-done = { $count } photos mises à la corbeille
gui-trash-quota-purged = La corbeille était pleine : ses { $count } photos les plus anciennes ont été supprimées, toutes copies comprises
gui-trash-failed = Les fichiers n’ont pas été mis à la corbeille : { $error }
gui-metadata-saved = Métadonnées enregistrées dans { $count } fichiers
gui-metadata-conflicts = { $count } modifiés hors de Helios depuis le dernier enregistrement, non écrasés
gui-metadata-refused = { $count } refusés (carte ou hors ligne)
gui-metadata-failed = { $count } non écrits
gui-metadata-not-saved = Les métadonnées n’ont pas été enregistrées dans les fichiers : { $error }
gui-library-rename-files = Renommer…
gui-library-move-to-folder = Déplacer vers un dossier…
gui-library-folder-find-missing = Retrouver le dossier manquant…
gui-files-rename-form = Renommer les fichiers
gui-files-pattern = modèle (date, time, camera, stem, seq entre accolades)
gui-files-move-form = Déplacer vers un dossier
gui-files-folder = dossier
gui-files-preview-verb = Aperçu
gui-folder-find-form = Retrouver le dossier manquant
gui-folder-new-place = son nouvel emplacement
gui-folder-find-verb = Relier
gui-files-not-moved = Aucun fichier déplacé : { $error }
gui-files-collisions = { $count } conflits de noms, rien n’a été déplacé : { $names }
gui-files-nothing = aucun fichier de ces photos ne peut être déplacé ici
gui-files-refused = { $count } copies laissées telles quelles (une carte, un disque non branché ou une copie d’un autre nœud)
gui-files-rename-title = Renommer { $count } fichiers ?
gui-files-rename-verb = Renommer
gui-files-move-title = Déplacer { $count } fichiers vers { $folder } ?
gui-files-move-verb = Déplacer
gui-files-renamed = { $count } fichiers renommés
gui-files-moved = { $count } fichiers déplacés
gui-folder-relinked = Dossier retrouvé : { $count } photos reliées
gui-files-failed = { $count } non déplacés
gui-folder-still-missing = { $count } toujours manquants
gui-library-quick-save = Enregistrer comme album…
gui-library-quick-clear = Vider la collection rapide
gui-library-quick-save-title = Enregistrer la collection rapide comme album
gui-library-quick-save-clear = puis vider la collection rapide
gui-library-quick-save-verb = Enregistrer
gui-library-quick-set-target = Définir comme cible
gui-library-quick-open = Ouvrir dans un panneau
gui-library-quick-panel-gone = Cette collection rapide a été supprimée
gui-library-quick-panel-count = { $count } photos
gui-library-quick-rename = Renommer…
gui-library-quick-delete = Supprimer la collection rapide
gui-library-quick-new = Nouvelle collection rapide…
gui-library-quick-tip-other = Déposez des photos ici ; son menu en fait la cible de B
gui-library-quick-new-title = Nouvelle collection rapide
gui-library-quick-rename-title = Renommer la collection rapide
gui-library-album-new = Nouvel album…
gui-library-album-add = Ajouter les photos sélectionnées
gui-library-album-remove = Retirer les photos sélectionnées
gui-library-album-rename = Renommer…
gui-library-album-delete = Supprimer l’album
gui-library-album-new-title = Nouvel album
gui-library-album-new-verb = Créer
gui-library-album-rename-title = Renommer l’album
gui-library-album-rename-verb = Renommer
gui-library-album-name = nom
gui-library-album-new-smart = Nouvel album dynamique…
gui-library-album-rules = Modifier les règles…
gui-library-album-smart-tip = Album dynamique : ses règles choisissent ses photos
gui-library-album-move = Déplacer vers un ensemble…
gui-library-set-new = Nouvel ensemble…
gui-library-set-new-in = Nouvel ensemble à l’intérieur…
gui-library-set-new-title = Nouvel ensemble d’albums
gui-library-set-delete = Supprimer l’ensemble, garder ses albums
gui-library-set-delete-all = Supprimer l’ensemble et ses albums
gui-library-set-tip = Ensemble d’albums : les photos de ses albums réunies
gui-library-drop-add = Ajouter { $count } photos
gui-library-drop-move = Déplacer { $count } photos ici (Ctrl copie)
gui-library-drop-smart = Pas ici : les règles d’un album dynamique choisissent ses photos
gui-library-drop-set = Pas ici : déposez les photos sur un des albums de l’ensemble
gui-library-set-top = Aucun ensemble (au premier niveau)
gui-library-set-hint = ensemble d’albums
gui-library-set-none = Aucun ensemble d’albums où le déplacer : créez-en un avec Nouvel ensemble…
gui-library-set-move-title = Déplacer « { $name } » vers un ensemble
gui-smart-new-title = Nouvel album dynamique
gui-smart-rules-title = Les règles de l’album dynamique
gui-smart-rules-verb = Appliquer
gui-rule-title = Les règles de l’album dynamique
gui-rule-add-condition = + Condition
gui-rule-add-group = + Groupe
gui-rule-remove = Retirer
gui-rule-up = Monter
gui-rule-down = Descendre
gui-rule-undo = Annuler
gui-rule-redo = Rétablir
gui-rule-cancel = Annuler
gui-rule-apply = Appliquer
gui-rule-of-rules = de ces règles
gui-rule-match-all = Toutes
gui-rule-match-any = Au moins une
gui-rule-match-none = Aucune
gui-rule-and = et
gui-rule-match-name = Règles à respecter
gui-rule-field-name = Champ
gui-rule-op-name = Comparaison
gui-rule-value-name = Valeur
gui-rule-high-name = Seconde valeur
gui-rule-unit-name = Unité
gui-rule-field-rating = note
gui-rule-field-label = étiquette de couleur
gui-rule-field-tag = mot-clé
gui-rule-field-flag = marque
gui-rule-field-folder = dossier
gui-rule-field-album = album
gui-rule-field-captured = date de prise de vue
gui-rule-field-camera = appareil
gui-rule-field-make = marque de l’appareil
gui-rule-field-lens = objectif
gui-rule-field-file-type = type de fichier
gui-rule-field-title = titre
gui-rule-field-description = description
gui-rule-field-iso = ISO
gui-rule-field-focal-length = focale
gui-rule-field-aperture = ouverture
gui-rule-field-shutter = vitesse d’obturation
gui-rule-field-focus = netteté (focus)
gui-rule-field-clip-white = hautes lumières brûlées (part)
gui-rule-field-clip-black = ombres bouchées (part)
gui-rule-field-presence = présence
gui-rule-field-backup = sauvegarde
gui-rule-field-cull = qualité
gui-rule-field-gps = a une position
gui-rule-field-text = nom ou mot-clé
gui-rule-field-keyword = branche de mots-clés
gui-rule-field-vfolder = dossier virtuel
gui-rule-op-eq = est
gui-rule-op-ne = n’est pas
gui-rule-op-lt = est inférieure à
gui-rule-op-le = est au plus
gui-rule-op-gt = est supérieure à
gui-rule-op-ge = est au moins
gui-rule-op-between = est entre
gui-rule-op-within = est dans
gui-rule-op-has = a
gui-rule-op-lacks = n’a pas
gui-rule-op-is = est
gui-rule-op-is-not = n’est pas
gui-rule-op-contains = contient
gui-rule-op-in = est dans
gui-rule-op-not-in = n’est pas dans
gui-rule-period-today = aujourd’hui
gui-rule-period-this-year = cette année
gui-rule-period-last = les derniers
gui-rule-unit-days = jours
gui-rule-unit-weeks = semaines
gui-rule-unit-months = mois
gui-smart-match = correspondance
gui-smart-rating = au moins (étoiles)
gui-smart-label = étiquette de couleur
gui-smart-flag = marque
gui-smart-tag = mot-clé
gui-smart-camera = appareil (contient)
gui-smart-file-type = type de fichier
gui-smart-folder = dossier (absolu)
gui-smart-taken-from = pris à partir du (AAAA-MM-JJ)
gui-smart-taken-to = pris jusqu’au (AAAA-MM-JJ)
gui-album-not-changed = L’album n’a pas été modifié : { $error }

gui-library-empty = Aucune photo pour l’instant : importez une carte ou un dossier, ou déposez des photos sur la fenêtre

gui-library-waiting-here = En attente de cet ordinateur

gui-library-waiting-on-node = En attente de { $node }

gui-library-images = Images

gui-library-keep-best = Garder la meilleure : la choisir, rejeter les autres

gui-library-key-date = Date de prise de vue

gui-library-key-keyword = Mot-clé
gui-library-key-gps = A une position

gui-library-key-tag = Balise

gui-library-no-cursor = Aucune image sous le curseur

gui-library-none = Aucune image
gui-viewport-no-image = Aucune image

gui-library-search = Rechercher des images

gui-library-advanced = Avancé

gui-library-advanced-tip = La recherche en lignes de règles, chacune modifiable

gui-library-sync = Synchroniser le zoom et le déplacement

gui-library-tags = Mots-clés

gui-stacks-accept-all = Tout accepter

gui-stacks-accept-checked = Accepter les piles cochées

gui-stacks-bracket = Bracketing de { $count }

gui-stacks-burst = Rafale de { $count }

gui-stacks-decline = Refuser

gui-stacks-left-out = { $count } images laissées de côté

gui-stacks-none = Aucune suggestion de piles en attente

gui-stacks-proposal = { $groups } piles proposées par { $resolver }

gui-stacks-show = Montrer

gui-stacks-suggest = Suggérer des piles

gui-stacks-suggest-hint = Sur les images sélectionnées (deux ou plus), sinon sur toutes les images

gui-stacks-top = Proposée au-dessus : la plus nette
gui-stacks-top-why = Proposée au-dessus : { $why }

gui-duplicates-asked = La garder comme copie de plus, ou l’ignorer ?

gui-duplicates-clear = Effacer les réponses données

gui-duplicates-declined = Ignoré

gui-duplicates-keep = Garder

gui-duplicates-keep-all = Tout garder

gui-duplicates-kept = Gardé comme copie de plus

gui-duplicates-located = Gardé comme copie de plus, selon la règle de l’import

gui-duplicates-none = Aucun doublon trouvé à l’import

gui-duplicates-of-library = Déjà dans la bibliothèque : { $at }

gui-duplicates-of-source = Le même fichier que { $first }, plus tôt dans cet import

gui-duplicates-skip = Ignorer

gui-duplicates-skip-all = Tout ignorer

gui-duplicates-skipped = Ignoré, selon la règle de l’import

gui-duplicates-waiting = { $count } doublons attendent une réponse

gui-duplicates-waiting-note = { $count } doublons attendent une réponse dans le panneau Doublons

gui-import-form-title = Importer des photos

gui-import-history = Historique

gui-import-history-added = { $count } ajoutées

gui-import-history-again = Importer à nouveau

gui-import-history-by = Par { $origin }

gui-import-history-counts = { $added } ajoutées, { $located } retrouvées, { $unchanged } inchangées, { $skipped } ignorées, { $failed } en échec

gui-import-history-failed = échec

gui-import-path = carte ou dossier

gui-import-verb = Importer

gui-import-window-add = Ajouter là où elles sont

gui-import-window-add-favourite = Ajouter aux favoris

gui-import-window-all-types = Tous les types

gui-import-window-camera-look = Appliquer le rendu par défaut du boîtier

gui-import-window-camera-look-help = Les raws d’un boîtier qui a un rendu boîtier par défaut partent de lui, comme première version

gui-import-window-cancel = Annuler

gui-import-window-card-inserted = { $card } insérée

gui-import-window-cards = Cartes et appareils

gui-import-window-change-into = Choisir où vont les copies

gui-import-window-choices = Choix

gui-import-window-choose-on-the-right = Choisissez les photos dans le panneau de droite : elles s'affichent ici.

gui-import-window-choose = Choisir un dossier

gui-import-window-contents = Contenu

gui-import-window-copy = Copier dans la bibliothèque

gui-import-window-counts = { $photos } photos, { $new } nouvelles, { $size }

gui-import-window-darktable = Lire les retouches darktable

gui-import-window-darktable-help = Chaque fichier .xmp, duplicata compris, devient une version de sa photo

gui-import-window-duplicates = Doublons

gui-import-window-duplicates-ask = Demander

gui-import-window-duplicates-keep = Garder

gui-import-window-duplicates-skip = Ignorer

gui-import-window-empty = Aucune photo dans les sources cochées

gui-import-window-example = ex. { $example }

gui-import-history-imports = Importations

gui-import-history-none = Aucun import pour l’instant

gui-import-window-folders = Dossiers

gui-import-window-favourites = Favoris

gui-import-window-import = Importer { $count }

gui-import-window-importing = Ces photos sont en cours d'import : suivez-le sur sa ligne ci-dessus ou dans l'Activité
gui-import-window-in-library = dans votre bibliothèque
gui-import-window-filtered = écarté par le filtre du profil d'import

gui-import-window-into = Dans

gui-import-window-jpeg-only = JPEG seulement

gui-import-window-layout-day = Par jour

gui-import-window-layout-flat = Un seul dossier

gui-import-window-layout-month = Par mois

gui-import-window-layout-year = Par année

gui-import-window-library-folder = Le dossier de la bibliothèque

gui-import-window-choices-own = { $source } : ses propres choix

gui-import-window-choices-default = { $source } : les choix par défaut

gui-import-window-own-choices = Ses propres choix d’import

gui-import-window-name = Nom

gui-import-window-name-custom = Personnalisé

gui-import-window-name-date-camera = Date, heure et appareil

gui-import-window-name-date-seq = Date et numéro

gui-import-window-name-date-stem = Date et nom

gui-import-window-name-original = Nom d’origine

gui-import-window-new-only = Nouvelles seulement

gui-import-window-no-cards = Aucune carte insérée

gui-import-window-no-favourites = Aucun pour l’instant

gui-import-window-no-sample = Cochez une photo pour voir un exemple

gui-import-window-none-ticked = Cochez les photos à importer

gui-import-window-nothing = Cochez une carte ou un dossier à importer

gui-import-window-offline = hors ligne

gui-import-window-open = Importer des photos…

gui-import-window-pair = RAW+JPG

gui-import-window-pair-short = R+J

gui-import-window-raw-only = Raw seulement

gui-import-window-reading = Lecture de { $path }
gui-import-window-listing = Liste en cours… { $count } photos pour l’instant

gui-import-window-last-import = Dernière importation le { $when }

gui-import-camera-picture = Image de l’appareil : { $camera }

gui-import-camera-photo-credit = Photo : { $author }, { $licence }, Wikimedia Commons

gui-import-window-remove-favourite = Retirer des favoris

gui-import-window-forget = Oublier ce dossier

gui-import-window-forget-hint = Retire ce que la carte des images sait des fichiers de ce dossier hors de la Bibliothèque ; il n’est plus enregistré tant que vous ne le listez pas

gui-import-window-select = Sélection :

gui-import-window-select-all = tout

gui-import-window-select-day = jour

gui-import-window-select-none = rien

gui-import-window-sources = Sources

gui-import-window-title = Importer des photos

gui-import-window-types = Types

gui-library-import = Importer…

gui-image-not-reopened = L’image laissée ouverte n’a pas pu être rouverte : { $error }

gui-image-opened = { $name } est ouverte

gui-image-opening = Ouverture de { $name }…

gui-import-accounts-merged = { $count } comptes { $connector } connectés avec la même adresse réunis en un : { $address }

gui-library-read = { $count } images dans la bibliothèque

gui-library-reading = Lecture de la bibliothèque…

gui-queue-cancel = Annuler
gui-queue-retry = Réessayer

gui-queue-resume = Reprendre
gui-queue-top = En tête
gui-queue-bottom = En fin

gui-queue-column-attempts = Tentatives

gui-queue-column-item = Élément

gui-queue-column-since = Depuis

gui-queue-column-state = État

gui-queue-column-where = Où

gui-queue-empty = Rien en file d’attente à { $node }

gui-queue-drop-join = Ajouter { $count } photos à l’exécution en attente à { $node }

gui-queue-drop-start = Exporter { $count } photos avec les derniers réglages d’export

gui-queue-here = Ce poste

gui-queue-hours = { $n } h

gui-queue-minutes = { $n } min

gui-queue-no-selection = Sélectionnez un nœud pour voir sa file d’attente

gui-queue-oldest-wait = Attente la plus longue : { $time }

gui-queue-on-node = Nœud { $name }

gui-queue-seconds = { $n } s

gui-queue-state-cancelled = Annulé

gui-queue-state-cancelling = Annulation

gui-queue-state-done = Terminé

gui-queue-state-failed = Échoué

gui-queue-state-paused = En pause

gui-queue-paused-quota = Le service demande d’attendre : reprise automatique
gui-queue-paused-asked = En pause : Reprendre pour continuer

gui-queue-paused-quota-until = Le service demande d’attendre : reprise dans { $time }

gui-queue-paused-sign-in = Le service a refusé la connexion : reconnectez-vous pour reprendre

gui-queue-state-running = En cours

gui-queue-state-waiting = En attente

gui-queue-summary = { $waiting } en attente, { $running } en cours, { $done } terminés, { $failed } échoués

gui-queue-title = File d’attente de { $node }

gui-macro-make-title = Faire une macro

gui-macro-fold-detail = Modifié : { $changes }

gui-macro-fold-discard = Abandonner

gui-macro-fold-discard-hint = Revenir à l'intérieur de la macro tel qu'il était

gui-macro-fold-expose = Les exposer

gui-macro-fold-expose-hint = Les paramètres modifiés deviennent ceux de la macro, leurs valeurs gardées sur cette image

gui-macro-fold-keep = La garder ouverte

gui-macro-fold-keep-hint = La replier plus tard

gui-macro-fold-title = { $node } a changé pendant qu'elle était ouverte

gui-macro-fold-version = Enregistrer comme version { $version }

gui-macro-fold-version-hint = Les modifications deviennent celles de la macro, dans { $file } ; ses autres nœuds gardent leur version

gui-macro-iface-title = Interface de { $node }

gui-macro-iface-verb = Enregistrer comme { $file }

gui-macro-iface-filter = Filtrer

gui-macro-iface-inner = Paramètres internes

gui-macro-iface-shown = Montrés par la macro

gui-macro-iface-unchanged = Rien n’a encore changé

gui-macro-iface-none = Rien n’est montré : cochez des paramètres internes à gauche

gui-macro-iface-up = Monter

gui-macro-iface-down = Descendre

gui-macro-iface-remove = Ne plus le montrer

gui-macro-iface-pick = Sélectionnez un paramètre montré pour régler son nom, sa plage et sa valeur par défaut

gui-macro-iface-name = Nom

gui-macro-iface-name-hint = Le même nom sur deux lignes les lie : une valeur règle les deux

gui-macro-iface-linked = Lié à la première ligne de ce nom : il est montré comme elle

gui-macro-iface-label = Libellé

gui-macro-iface-description = Description

gui-macro-iface-unit = Unité

gui-macro-iface-group = Groupe

gui-macro-iface-default = Sa propre valeur par défaut

gui-macro-iface-range = Plage

gui-macro-iface-range-from = De

gui-macro-iface-range-to = À

gui-macro-iface-soft = Une plage souple

gui-macro-iface-soft-range = Plage souple

gui-macro-iface-new-slider = Nouveau curseur sémantique

gui-macro-iface-new-slider-hint = Un curseur qui déplace plusieurs nombres internes, chacun selon sa courbe

gui-macro-iface-point = x : la valeur du curseur ; y : la valeur interne à cet endroit

gui-macro-iface-point-add = Ajouter un point

gui-macro-iface-drive-remove = Ne plus le piloter

gui-macro-iface-drive-add = Piloter un autre paramètre

gui-macro-iface-driven = Paramètre piloté

gui-macro-iface-default-value = Valeur par défaut

gui-macro-iface-options = Options gardées

gui-macro-make-verb = Faire

gui-macro-name = nom

gui-macro-publish-detail = Écrit { $composite } dans { $library }, d’où chaque espace de travail l’ajoute depuis le menu Ajouter du graphe. La publication n’est pas annulée : Ctrl+Z laisse le fichier ; supprimez-le de ce dossier pour la retirer. Une modification ultérieure est publiée comme une nouvelle version.

gui-macro-publish-title = Publier { $name } dans votre bibliothèque ?

gui-macro-publish-verb = Publier

gui-macro-published = { $composite } publiée dans { $file } : l’annulation ne la retire pas

gui-modules-fold-hint = Replier { $node } en un seul nœud

gui-modules-macro = macro { $version }

gui-modules-open-hint = Ouvrir { $node } : ses modules affichés

gui-modules-make-macro = Faire une macro…

gui-modules-make-macro-hint = Regrouper les modules sélectionnés en un seul nœud (Ctrl+G dans le graphe)

gui-modules-macro-interface = Interface…

gui-modules-macro-interface-hint = Choisir les paramètres que { $node } montre, enregistrés comme une nouvelle version

gui-modules-macro-publish = Publier…

gui-modules-macro-publish-hint = Copier cette version de { $node } dans votre bibliothèque, pour le menu Ajouter de chaque espace de travail ; demandé d’abord, et non annulable

gui-modules-save-workshop = Enregistrer comme atelier…

gui-modules-save-workshop-hint = Donner à { $node } une intention et des cibles réglées par image, enregistrées comme nouvelle version (expérimental)

gui-modules-macro-update = Passer à la version { $version }

gui-modules-macro-update-hint = Passer { $node } à la version { $version } de sa macro, ses valeurs reprises par nom

gui-workshops-experimental = Expérimental : peut changer ; ce qu’il enregistre reste une macro

gui-workshops-none = Aucun atelier dans cet espace de travail pour l’instant

gui-workshops-aim = Régler à nouveau

gui-workshops-aim-hint = Résoudre à nouveau ses cibles sur l’image ouverte (une étape d’annulation)

gui-workshops-aimed = cible : { $measure } à { $value } { $unit }

gui-workshops-applied = Appliqué : { $node }

gui-workshops-applied-hint = Sélectionner son nœud, pour le régler ci-dessous

gui-workshops-apply = Appliquer

gui-workshops-apply-hint = Insérer { $name } après le nœud d’où l’image est montrée, réglé sur l’image ouverte (une étape d’annulation)

gui-workshops-find = Chercher

gui-workshops-find-hint = ce que vous voulez : plus clair, moins de contraste…

gui-workshops-library = Votre bibliothèque

gui-workshops-measure-clip = écrêtage

gui-workshops-measure-contrast = contraste

gui-workshops-measure-ratio = écart entre zones

gui-workshops-measure-high = hautes lumières

gui-workshops-measure-median = tons moyens

gui-workshops-no-image = Ouvrez une image pour le régler

gui-workshops-none-found = Aucun atelier trouvé pour ces mots

gui-workshops-open = Ouvrir dans le graphe

gui-workshops-shipped = Fournis avec Helios

gui-workshops-save-intent = à quoi il sert

gui-workshops-save-keywords = mots-clés, séparés par des virgules

gui-workshops-save-target = { $param } : cible

gui-workshops-save-target-now = { $param } : cible (l’image maintenant : { $now })

gui-workshops-save-title = Enregistrer { $node } comme atelier

gui-workshops-save-value = { $param } : valeur (IL, ou % pour clip.high)

gui-workshops-save-verb = Enregistrer sous { $file }

gui-workshops-unit-percent = %

gui-workshops-unit-stops = IL

gui-workshops-workspace = Cet espace de travail

gui-workshops-describe = Décrivez ce que vous voulez

gui-workshops-describe-hint = contre-jour, la montagne et le ciel trop contrastés…

gui-workshops-design = Concevoir un atelier

gui-workshops-design-cancel = Annuler

gui-workshops-design-hint = Demander à votre propre agent (par MCP) un atelier fait pour ces mots ; Helios le vérifie sur l’image ouverte et l’applique en une étape d’annulation

gui-workshops-design-waiting = En attente de votre agent : il lit helios_workshop_context et envoie un brouillon avec helios_workshop_design

gui-workshops-designed = Conçu : { $workshop }

gui-workshops-ghost = { $param } : { $value } proposé par { $author }

gui-workshops-ghost-accept = Accepter

gui-workshops-ghost-accept-hint = Mettre cette valeur (une étape d’annulation) ; déplacez plutôt le curseur pour la remplacer

gui-workshops-ghost-reject = Rejeter

gui-workshops-session = Session enregistrée : { $steps } étapes

gui-workshops-session-keep = Garder

gui-workshops-session-keep-hint = Garder l’enregistrement de cette session : qui a réglé quoi, pourquoi, et ce que mesurait l’image. Non gardée, elle est abandonnée à sa fin
gui-workshops-automatic = Rendre automatique
gui-workshops-automatic-hint = Faire de vos réglages un atelier pour d’autres photos : une cible là où une mesure explique une valeur, sinon la même valeur ; vous confirmez chaque ligne
gui-workshops-row-target = Même cible
gui-workshops-row-fixed = Même valeur { $value }
gui-workshops-row-ai = Garder l’IA
gui-workshops-zone-parametric = Masque paramétrique
gui-workshops-ai-none = IA par photo : aucune
gui-workshops-ai-left = IA par photo : { $junctions } jonctions, { $calls } appels
gui-history-workshop-accept = Atelier « { $name } » : une photo acceptée
gui-history-workshop-decide = Atelier « { $name } » : une jonction décidée
gui-history-workshop-fix = Atelier « { $name } » : une photo corrigée
gui-history-workshop-revert = Atelier « { $name } » : une photo rétablie
gui-workshops-flag-ai-budget = budget IA épuisé
gui-workshops-flag-at-limit = à sa limite
gui-workshops-flag-deviation = loin des photos de test
gui-workshops-flag-fallback = pas d’IA : valeur de repli
gui-workshops-flag-low-confidence = IA incertaine
gui-workshops-flag-not-monotonic = visée impossible
gui-workshops-flag-target-missed = cible manquée
gui-workshops-flag-unlike = différente des photos de test
gui-workshops-review-accept = Accepter
gui-workshops-review-accept-hint = Écrire cette photo avec les valeurs trouvées par la passe, signalements compris
gui-workshops-review-accepted = acceptée
gui-workshops-review-applied = appliquée
gui-workshops-review-close = Fermer
gui-workshops-review-counts = { $photos } photos, { $flagged } à revoir, { $held } retenues ; appels IA : { $calls }
gui-workshops-review-decide = Décider
gui-workshops-review-decide-hint = Répondre à cette jonction pour cette photo : inscrit dans le carnet de décisions de l’atelier, une nouvelle passe la reprend
gui-workshops-review-failed = en échec
gui-workshops-review-fixed = corrigée à la main
gui-workshops-review-flagged-only = Seulement les photos à revoir
gui-workshops-review-held = retenue
gui-workshops-review-last = Revoir la dernière passe
gui-workshops-review-refresh = Actualiser
gui-workshops-review-rerun = Relancer retenues et décidées ({ $count })
gui-workshops-review-rerun-hint = Relancer l’atelier sur les photos retenues et celles dont une jonction est décidée : une nouvelle passe, une étape d’annulation
gui-workshops-review-revert = Rétablir
gui-workshops-review-revert-hint = Retirer la version de la passe pour cette photo : son édition d’avant la passe redevient courante
gui-workshops-review-reverted = rétablie
gui-workshops-review-set = Fixer
gui-workshops-review-set-hint = Corriger cette valeur à la main sur cette photo : une nouvelle version, son signalement levé
gui-workshops-review-stopped = a arrêté la passe
gui-workshops-review-title = Revue : { $name }, passe { $n }
gui-workshops-review-unchanged = inchangée
gui-workshops-review-value = { $slider } : { $before } avant, { $after } après ({ $source })
gui-workshops-source-ai = IA
gui-workshops-source-aimed = visée
gui-workshops-source-fallback = repli
gui-workshops-source-fixed = fixe
gui-workshops-source-user = à la main
gui-workshop-run-job = Atelier « { $name } »
gui-workshops-confirm = Confirmer
gui-workshops-confirm-hint = Écrire la version suivante de l’atelier avec ces choix, en une seule étape d’annulation ; une ligne gardée en IA est demandée à chaque photo

gui-workshops-session-kept = Gardée

gui-workshops-send-proxy = Laisser l’agent voir un petit aperçu de la photo (cette session seulement)

gui-library-import-photos = Importer des photos…

gui-import-dropped-title = { $count ->
    [one] Importer { $count } élément
   *[other] Importer { $count } éléments
}

gui-import-copy = Copier les photos dans le dossier de la bibliothèque

gui-import-copy-help = Décoché : les photos restent où elles sont, référencées sur place

gui-import-darktable = Lire les retouches darktable (fichiers .xmp)

gui-import-darktable-help = Chaque fichier annexe, doublons compris, devient une version de sa photo

gui-import-remember = Mémoriser pour cet espace de travail

gui-import-remember-help = La source d’import de l’espace de travail : le prochain import ne demande plus

gui-import-darktable-failed = { $sidecar } : non conservé : { $error }

gui-import-darktable-report = { $sidecar } : { $report }

gui-import-failed = L’import a échoué : { $error }

gui-import-ended = { $photos } photos importées, { $edits } retouches darktable

gui-import-ended-reported = { $photos } photos importées, { $edits } retouches darktable ; { $reported } pas conservées en entier : voir le panneau Journal

gui-import-cancelled = L’import a été annulé : { $photos } photos importées

gui-import-metadata = { $photos } photos ont reçu leurs notes, étiquettes ou mots-clés de l’importateur

gui-import-no-library = Aucune bibliothèque n’est ouverte : lancez Helios avec une bibliothèque (--vault FICHIER) pour importer des photos

gui-import-no-library-error = Aucune bibliothèque n’est ouverte : { $error }

gui-importer-folder = dossier

gui-importer-file = fichier

gui-importer-form-title = Importer depuis { $importer }

gui-importer-scanned = { $importer } : { $found } photos trouvées dans { $source }, { $refused } écartées

gui-importer-refused = { $importer } : { $path } écarté : { $why }

gui-importer-warning = { $importer } : { $warning }

gui-log-empty = Rien à signaler pour l’instant

gui-log-clear = Effacer

gui-workspace-library-darktable = lire les retouches darktable (fichiers .xmp) à l’import

gui-export-open-folder = Ouvrir le dossier

gui-export-queued = Export de { $count } photos vers { $folder }

gui-export-scope = photos

gui-export-scope-help = selected : les { $selected } sélectionnées ; shown : les { $shown } que montre la bibliothèque

gui-export-format = format

gui-export-quality = qualité JPEG

gui-export-quality-help = de 1 à 100, pour le JPEG seulement

gui-export-bits = bits par canal du PNG

gui-export-long-edge = grand côté (pixels)

gui-export-long-edge-help = Le plus grand côté au plus ; 0 garde la pleine taille

gui-export-space = espace colorimétrique

gui-export-folder = dossier

gui-export-pattern = noms des fichiers

gui-export-pattern-help = Comme un import renomme : { $fields } ; l’extension suit le format

gui-export-clash = quand un nom de fichier est déjà pris

gui-export-remember = Retenir pour cet espace de travail

gui-export-remember-help = Les réglages d’export de l’espace de travail : le prochain export part d’eux

gui-export-form-title = Exporter des photos

gui-export-verb = Exporter

gui-export-image-failed = { $image } : non exportée : { $error }

gui-export-cancelled = L’export a été annulé : { $written } photos écrites dans { $folder }

gui-export-ended-failed = { $written } photos exportées dans { $folder } ; { $failed } en échec : voir le panneau Journal

gui-export-ended = { $written } photos exportées dans { $folder }

gui-export-ended-skipped = { $outcome } ({ $skipped } laissées de côté : leur fichier existe)

gui-export-failed = L’export n’a pas démarré : { $error }

gui-status-health-problem = { $count ->
    [one] Bilan de santé : { $count } point demande votre attention, un problème
   *[other] Bilan de santé : { $count } points demandent votre attention, dont un problème
}

gui-status-health-warning = { $count ->
    [one] Bilan de santé : { $count } point demande votre attention
   *[other] Bilan de santé : { $count } points demandent votre attention
}

gui-status-health-show = Ouvrir le bilan de santé

gui-activity-importing = Importation { $done }/{ $total }

gui-activity-importing-start = Importation…

gui-activity-percent = { $label } { $percent } %

gui-activity-idle = Activité : aucune tâche de fond en cours

gui-activity-show = Afficher les tâches de fond

gui-activity-running = { $count ->
    [one] { $count } tâche de fond en cours
   *[other] { $count } tâches de fond en cours
}

gui-activity-failed = { $count ->
    [one] { $count } tâche de fond a échoué
   *[other] { $count } tâches de fond ont échoué
}

gui-activity-paused = { $count ->
    [one] { $count } tâche de fond en pause
   *[other] { $count } tâches de fond en pause
}

gui-activity-goes-on = Reprise à { $time }

gui-health-checking = Vérification…

gui-health-check-now = Vérifier maintenant

gui-health-not-yet = Pas encore vérifié : les vérifications tournent en arrière-plan.

gui-health-undo-ignore = Afficher à nouveau

gui-health-fix = Corriger…

gui-health-about = Helios vérifie les sauvegardes, les disques, le GPU, les plugins et les instantanés du catalogue en arrière-plan : peu après le démarrage, chaque jour, et quand un disque arrive ou part.

gui-health-fix-confirm = Corriger

gui-health-ignored-row = ignoré

gui-health-status = État

gui-health-summary-ok = Tout va bien

gui-health-summary-problems = Problèmes : { $problems }, avertissements : { $warnings }

gui-health-summary-warnings = Avertissements : { $count }

gui-settings-health = Santé

gui-settings-health-check = Bilan de santé

gui-settings-history = Historique
gui-settings-library-trash = Corbeille

gui-settings-image-map = Carte des images

gui-health-ignore = Ignorer

health-card-short = { $card } ne peut pas encore être formatée

health-card-short-detail = Photos sans toutes leurs sauvegardes : { $count }. Gardez la carte.

health-cards = Cartes prêtes à formater

health-changed-outside = Photos modifiées hors de Helios

health-changed-outside-detail = Une autre application a réécrit leurs fichiers. Elles restent dans votre Bibliothèque avec leurs retouches ; leurs vignettes ont été refaites.

health-changed-outside-some = { $count } photos modifiées hors de Helios

health-check-crashed = La vérification { $check } a échoué

health-check-crashed-detail = Elle s’est arrêtée avant de pouvoir dire quoi que ce soit.

health-fix-acknowledge-changed = Pris en compte

health-fix-verify = Sauvegarder maintenant, ce qui les vérifie

health-free-space = Espace libre

health-free-space-ok = { $volume } a de la place

health-free-space-low = { $volume } manque de place

health-free-space-full = { $volume } est presque plein

health-free-space-detail = { $free } libres sur { $capacity } ({ $percent } %)

health-fix-back-up-now = Sauvegarder maintenant

health-fix-library-folder = Ouvrir le dossier de la bibliothèque

health-fix-no-destination = Aucun disque de sauvegarde branché : ouvrir la page Stockage

health-fix-plug-in = Brancher { $volume } pour sauvegarder

health-fix-set-strategy = Définir une stratégie de sauvegarde

health-fix-show-volume = Le montrer dans la page Stockage

health-vault-integrity = Intégrité du catalogue

health-vault-ok = Le catalogue est sain

health-vault-ok-detail = { $file } a passé la vérification rapide de SQLite

health-library = La bibliothèque

health-library-closed = La bibliothèque ne s'ouvre pas

health-library-closed-detail = { $file } : { $error }

health-library-no-room = Le disque de la bibliothèque est presque plein

health-library-no-room-detail = { $free } libres sur { $capacity } sur { $volume } : la bibliothèque a besoin de place pour grandir.

health-library-ok = La bibliothèque s'ouvre et a de la place

health-library-ok-detail = { $file }

health-library-folder = Dossier de la bibliothèque

health-library-folder-none = Aucun dossier de bibliothèque choisi

health-library-folder-none-detail = Les imports qui copient les photos et les photos choisies n'ont nulle part où aller : ils demandent d'abord un dossier.

health-library-folder-ok = Un dossier de bibliothèque est choisi

health-library-folder-ok-detail = { $folder }

health-fix-choose-library-folder = Choisir un dossier…

health-met = Photos sauvegardées

health-met-ok = Chaque photo a ses sauvegardes

health-met-ok-detail = Photos vérifiées : { $count }

health-met-short = Photos sans toutes leurs sauvegardes : { $count }

health-met-short-detail = Copies vérifiées que { $name } demande par photo : { $copies }

health-seen = Disques de sauvegarde vus récemment

health-seen-ok = Chaque disque de sauvegarde a été vu récemment

health-seen-ok-detail = Dans les { $limit } derniers jours

health-seen-stale = { $volume } a été vu pour la dernière fois il y a { $days } jours

health-seen-stale-detail = Ses sauvegardes ne sont pas tenues à jour tant qu'il reste absent (plus de { $limit } jours).

health-strategy = Stratégie de sauvegarde

health-strategy-none = Aucune sauvegarde n'est configurée

health-strategy-none-detail = Chaque photo n'a qu'une copie, dans la bibliothèque : un disque qui lâche la perd.

health-strategy-set = Les sauvegardes suivent { $name }

health-strategy-set-detail = Copies vérifiées par photo : { $copies }

health-unverified = Copies vérifiées

health-unverified-detail = Une copie compte une fois relue et conforme à son empreinte.

health-unverified-some = Photos dont des copies de sauvegarde ne sont pas vérifiées : { $count }

health-vault-damaged = Le catalogue est endommagé

health-vault-damaged-detail = { $file } : { $first } ({ $count } erreurs). Restaurez un instantané du catalogue.

health-vault-unreadable = Le catalogue ne peut pas être vérifié

health-vault-unreadable-detail = { $file } : { $error }

init-library-folder = Dossier de la bibliothèque

init-library-folder-why = Les imports y copient les photos, et les photos choisies y vont.

look-load-failed = impossible de lire la photo : { $error }

look-render-failed = impossible de développer le raw : { $error }

gui-library-offline-on = Sur { $volume }, vu pour la dernière fois le { $date } sur { $node }

gui-library-offline-unknown = Sur un disque qui n’est pas branché

gui-library-node-offline-badge = Hors ligne

gui-library-missing-note = Manquante : son fichier n’est plus où il était, et aucune autre copie n’est connue

gui-library-plug-in = Branchez { $volume } pour ouvrir cette photo (vu pour la dernière fois le { $date } sur { $node })

gui-library-badge-quick = rapide

gui-library-cannot-open = La bibliothèque ne peut pas être ouverte : { $error }

gui-library-badge-missing = manquante

gui-storage-intro = Les disques que Helios a vus. Nommez-les et dites à quoi sert chacun : Helios n’écrit que sur les disques de bibliothèque, d’archive, de sauvegarde et de travail.

gui-storage-kind-internal = Disque interne

gui-storage-kind-external = Disque externe

gui-storage-kind-removable = Carte ou clé

gui-storage-kind-share = Partage réseau

gui-storage-kind-remote = Stockage distant

gui-storage-role-library = Bibliothèque

gui-storage-role-storage = Stockage

gui-storage-role-ingest = Source

gui-storage-role-scratch = Travail

gui-storage-strategy-none = Aucune sauvegarde configurée

gui-storage-summary = { $online } en ligne, { $offline } hors ligne

gui-storage-name-hint = Son nom ; Entrée l’enregistre

gui-storage-online = en ligne

gui-storage-offline = hors ligne

gui-storage-free = { $free } libres sur { $capacity }

gui-storage-backup-now = Sauvegarder maintenant

gui-storage-backup-off-site = L’une d’elles hors site

gui-storage-backup-on = Garder des copies de sauvegarde vérifiées de chaque photo

gui-storage-backup-on-connect = Quand un disque de sauvegarde est branché

gui-storage-backup-on-import = Après chaque import

gui-storage-card-safe = peut être formatée

gui-storage-card-waiting = pas encore à formater

gui-storage-dest-storage = Tout emplacement de stockage

gui-storage-off-site = Hors site

gui-storage-off-site-hint = Gardé loin des autres disques (un autre bâtiment)

gui-storage-raid = RAID

gui-storage-raid-note = Un RAID compte pour une seule copie : il survit à un disque mort, pas à une suppression ni à un vol.

gui-storage-node = Dans { $node }

gui-storage-last-seen = Vu pour la dernière fois le { $date } sur { $node }

gui-storage-mark-explain = Ce disque n’est connu que par son nom de volume et sa taille : Helios pourrait le confondre avec un autre. Le marquer écrit un petit fichier, .helios/volume.json, à sa racine : rien d’autre ne change sur le disque.

gui-storage-mark-title = Marquer { $disk } ?

gui-storage-mark-confirm = Écrire le fichier d’identité

gui-storage-mark = Marquer ce disque…

gui-storage-forget-hint = Retire ce que la carte des images sait des fichiers de ce volume hors de la Bibliothèque ; le volume reste connu

gui-import-window-profile = Profil d’import

gui-import-window-manage-profiles = Gérer les profils…

gui-import-profile-library = Bibliothèque

gui-import-profile-summary-added = Ajoutées là où elles sont

gui-import-profile-summary-applied = mots-clés ou marques appliqués

gui-import-profile-summary-ask = doublons demandés

gui-import-profile-summary-copied = Copiées dans { $place }

gui-import-profile-summary-filtered = filtrées

gui-import-profile-summary-keep = doublons gardés

gui-import-profile-summary-original = noms d’origine

gui-import-profile-summary-renamed = renommées { $pattern }

gui-import-profile-summary-skip = doublons ignorés

gui-import-profiles-title = Profils d’import

gui-import-profiles-new = Nouveau

gui-import-profiles-new-name = Nouveau profil

gui-import-profiles-duplicate = Dupliquer

gui-import-profiles-copy-of = Copie de { $name }

gui-import-profiles-rename = Renommer

gui-import-profiles-delete = Supprimer

gui-import-profiles-save-name = Enregistrer

gui-import-profiles-default-for = Par défaut pour

gui-import-profiles-example = Exemple

gui-import-profiles-copy = Copie

gui-import-profiles-copy-help = Une source qui ne peut pas être ajoutée là où elle est, ou qui est effacée après l’import, est toujours copiée

gui-import-profiles-naming = Nommage

gui-import-profiles-filter = Filtre

gui-import-profiles-apply = Appliquer

gui-import-profiles-advanced = Avancé

gui-import-profiles-done = Terminé

gui-import-window-totals = { $photos ->
    [one] { $photos } photo, { $size }
   *[other] { $photos } photos, { $size }
}
gui-catalogue-days = il y a { $days } jours
gui-catalogue-here = à côté du catalogue
gui-catalogue-none = Aucun instantané pour l'instant.
gui-catalogue-on-disk = sur { $disk }
gui-catalogue-one-day = il y a 1 jour
gui-catalogue-restore = Restaurer…
gui-catalogue-restore-ask = Restaurer le catalogue depuis l'instantané d'{ $when } ? Les changements faits depuis sont perdus. Le catalogue actuel est mis de côté, et Helios se ferme puis redémarre sur l'instantané.
gui-catalogue-restore-confirm = Restaurer et redémarrer

gui-catalogue-restore-dropped = Restauration du catalogue annulée : Helios n’a pas quitté, le catalogue n’a donc pas été remplacé. Demandez à nouveau la restauration.

gui-catalogue-restore-title = Restaurer le catalogue ?

gui-catalogue-snapshot-now = Instantané maintenant
gui-catalogue-today = aujourd'hui
gui-backup-wizard = Configurer les sauvegardes
gui-backup-wizard-about = Helios garde des copies vérifiées de chaque photo sur vos disques de sauvegarde : choisissez combien, où et quand.
gui-backup-wizard-step-copies = Copies
gui-backup-wizard-copies = Copies de chaque photo
gui-backup-wizard-copies-about = Chaque copie est sur un disque différent, en plus de la photo dans la bibliothèque. Deux copies survivent à la panne d'un disque.
gui-backup-wizard-step-destination = Disques
gui-backup-wizard-destination = Copier sur
gui-backup-wizard-destination-storage = Tout emplacement de stockage
gui-backup-wizard-destination-help = Marquez un disque comme stockage dans Stockage › Volumes ; un disque par copie.
gui-backup-wizard-step-off-site = Hors site
gui-backup-wizard-off-site = Garder l'une des copies hors site
gui-backup-wizard-off-site-help = Un disque gardé ailleurs survit à un incendie ou à un vol : marquez-le hors site dans Stockage › Volumes.
gui-backup-wizard-step-when = Quand
gui-backup-wizard-when-about = Sauvegarder maintenant, sur la page Sauvegarde, fait des copies à tout moment.
gui-backup-wizard-on-import = Après chaque import
gui-backup-wizard-on-connect = Quand un disque de sauvegarde est branché
gui-backup-wizard-finish = Utiliser cette stratégie
gui-backup-wizard-open = Configurer les sauvegardes…

gui-compare-first = Comparer montre { $count } photos au plus : les { $count } premières sont comparées
gui-compare-full = Comparer montre { $count } photos au plus : les autres n’ont pas été ajoutées

gui-compare-rating = Note de la photo active

gui-compare-too-few = Sélectionnez deux photos ou plus pour les comparer

gui-workspace-library-compare = s’ouvre dans Comparer, les photos côte à côte

gui-library-compare = Comparer

gui-library-compare-tip = Les photos sélectionnées côte à côte (C)

gui-library-sort-captured = Date de prise de vue

gui-library-sort-imported = Date d’import

gui-library-sort-name = Nom de fichier

gui-library-sort-rating = Note

gui-library-sort-edited = Dernière retouche

gui-library-sort-size = Taille du fichier

gui-library-sort-id = Contenu

gui-library-sort-tip = Trier par

gui-library-sort-ascending = Croissant : la plus ancienne, la plus petite ou A d’abord

gui-library-sort-descending = Décroissant : la plus récente, la plus grande ou Z d’abord

gui-quit-title = Quitter Helios ?

gui-quit-jobs-detail = { $count } tâches en cours ; quitter les annule

gui-quit-verb = Quitter

gui-quit-unsaved-detail = Quitter maintenant la perd : { $why }

gui-quit-unsaved-discard = Quitter sans enregistrer

gui-quit-unsaved-save = Enregistrer

gui-quit-unsaved-title = Une retouche n’a pas pu être enregistrée

gui-consent-allow = Autoriser

gui-consent-asks = { $plugin } vous demande l’autorisation de :

gui-consent-declined = Rien n’a changé : { $plugin } ne fonctionne pas sans ces autorisations. Vous pourrez les accorder plus tard dans Réglages > Extensions.

gui-consent-deny = Ne pas autoriser

gui-consent-from = Extension { $id }

gui-consent-later = Helios retient votre réponse ; Réglages > Extensions permet de la changer.

gui-consent-title = Autoriser { $plugin } ?

gui-settings-plugin-granted = Autorisé

gui-settings-plugin-no-capability = Elle ne demande aucune autorisation.

gui-settings-plugin-reason = Pourquoi

gui-settings-plugin-refused = Les réglages de cette extension ne sont pas affichés : { $problems }
gui-settings-plugin-page = Page déclarée
gui-settings-plugin-page-refused = Une partie de la page de cette extension n’est pas affichée : { $problems }
gui-settings-plugin-controls = Contrôles
gui-settings-plugin-controls-refused = Une partie des contrôles de cette extension n’est pas affichée : { $problems }

gui-settings-plugin-settings = Réglages

gui-settings-plugins = Extensions

gui-settings-plugins-capabilities = Autorisations

gui-settings-reset = Réinitialiser Helios

gui-settings-snapshots = Instantanés

gui-settings-storage = Stockage

gui-settings-strategy = Stratégie

gui-settings-strategy-copies = Copies

gui-settings-strategy-destinations = Sur

gui-settings-strategy-online = Disques branchés

gui-settings-volume-backup = Sauvegarde

gui-settings-volume-forget = Oublier…

gui-settings-volume-forget-title = Oublier ce qui a été vu sur { $disk } ?

gui-settings-volume-forget-verb = Oublier

gui-settings-volume-kind = Type

gui-settings-volume-name = Nom

gui-settings-volume-photos = Photos

gui-settings-volume-scan = Analyser maintenant

gui-settings-volume-seen = Vu

gui-oauth-client-built-in = Le client de Helios

gui-oauth-client-environment = Celui de l’environnement

gui-oauth-client-none = Aucun dans cette version : utilisez le vôtre

gui-oauth-client-own = Votre propre client

gui-settings-accounts-clients = Utiliser mon propre client OAuth

gui-settings-accounts-list = Comptes d’import

gui-settings-client-helios = Utiliser le client de Helios

gui-settings-client-id = Votre ID client

gui-settings-client-secret = Votre code secret client

gui-settings-client-secret-help = Gardé dans le trousseau et jamais réaffiché : saisissez-le de nouveau pour le changer.

gui-settings-client-used = Client utilisé

gui-settings-clients-about = Helios se connecte à ces services avec son propre client OAuth. Pour utiliser le vôtre à la place (une application de bureau que vous avez enregistrée auprès du service), donnez son ID client et son code secret : ils restent dans le trousseau de cet ordinateur. Reconnectez-vous ensuite.

gui-settings-clients-none = Aucun service se connectant par OAuth n’est installé.

gui-settings-danger = Zone de danger

gui-settings-decisions = Décisions

gui-settings-destinations = Destinations

gui-settings-display = Affichage

gui-settings-display-no-screens = Aucun écran connu pour l’instant.

gui-settings-display-screen = Écran

gui-settings-display-screens = Écrans

gui-settings-display-shows = Affiche

gui-settings-display-shows-help = Corrige ce que le système dit de ce que montre cet écran ; Auto suit le système. Le HDR est seulement détecté et indiqué : un écran HDR est pour l’instant traité comme un écran à gamut étendu.

gui-settings-display-system-says = Le système dit

gui-settings-experimental = Expérimental

gui-settings-focus-import = Fenêtre d’import

gui-settings-focus-library = { $window } : bibliothèque { $library }

gui-settings-focus-main = Fenêtre principale

gui-settings-focus-workspace = { $window } : espace de travail { $workspace }, bibliothèque { $library }

gui-settings-focus-workspace-alone = { $window } : espace de travail { $workspace }

gui-settings-for-library = Cette bibliothèque

gui-settings-for-library-about = tant que cette bibliothèque est ouverte

gui-settings-for-workspace = Cet espace de travail

gui-settings-for-workspace-about = tant que cet espace de travail est ouvert

gui-settings-hardware = Matériel

gui-health-owner-storage = Stockage

gui-health-owner-library = Bibliothèque

gui-health-owner-backup = Sauvegardes

gui-health-owner-gpu = GPU

gui-health-owner-plugins = Extensions

gui-health-owner-catalogue = Catalogue

gui-health-owner-other = Autres vérifications

gui-import-auto-ask = { $files } nouvelles photos ({ $size }) sur { $source } : plus qu’un import automatique n’en prend sans demander

gui-import-auto-confirm = Premier import automatique depuis { $source } : vérifiez les photos, puis Importer le confirme

gui-import-auto-confirmed = Import automatique confirmé : il se fera désormais tout seul

gui-import-auto-held = Les imports automatiques sont suspendus : { $source } n’est pas importé

gui-import-auto-open = Ouvrir

gui-import-auto-paused = Imports automatiques suspendus

gui-import-auto-resume = Reprendre

gui-import-auto-resumed = Imports automatiques repris

gui-settings-automatic-imports = Imports automatiques

gui-settings-backup = Sauvegarde

gui-settings-caches = Caches

gui-settings-catalogue = Catalogue

gui-settings-catalogue-about = Des instantanés vérifiés du catalogue (notes, étiquettes, retouches) : gardés à côté de lui et copiés sur les disques de sauvegarde branchés.

gui-import-no-library-folder = Choisissez d'abord un dossier de bibliothèque : les imports y copient les photos (menu Helios › Configurer Helios…).


gui-init-library-folder-help = Un dossier sur un disque qui a de la place pour vos photos ; il est créé s'il manque.

gui-init-wizard = Configurer Helios

gui-init-wizard-about = Quelques choix avant les premières photos : chacun se change plus tard.

gui-init-wizard-finish = Terminer

health-library-folder-unwritable = Le dossier de la bibliothèque n'est pas accessible en écriture

health-library-folder-unwritable-detail = { $folder } manque ou est en lecture seule : les imports ne peuvent pas y copier les photos.

library-folder-no-room = Ce disque a { $free } Mio libres : choisissez un dossier qui a de la place pour les photos.

library-folder-not-absolute = Donnez le chemin complet du dossier.

library-folder-not-writable = Helios ne peut pas écrire dans ce dossier : { $why }

gui-import-albums-reading = Lecture des albums…

gui-import-albums-more = Plus d’albums

gui-import-albums-none = Aucun album

gui-import-albums-failed = Impossible de lire les albums :

gui-import-album-reading = Lecture de l’album…

gui-import-album-failed = Impossible de lire l’album :

gui-import-album-choose = Choisissez un album sous le compte, dans Sources.

gui-import-history-show = Montrer dans la bibliothèque

gui-import-session-ended = L’importation est terminée : ses photos sont dans la bibliothèque

gui-import-session-show = Montrer dans la bibliothèque

gui-library-imports = Importations

gui-library-imports-none = Aucune importation pour l’instant
gui-library-explorer-physical = Physique
gui-library-explorer-dates = Dates
gui-library-vfolders-none = Aucun dossier pour l’instant
gui-library-vfolders-home = Dossier personnel
gui-library-vfolders-root-tip = La racine de la bibliothèque : toutes les photos
gui-library-explore-empty = Aucune photo à explorer pour l’instant
gui-library-explore-filtered = Filtré : { $filters }
gui-library-count-of = { $shown } sur { $total }
gui-library-dates-none = Aucune date de prise de vue lue pour l’instant
gui-history-vfolder-create = Créer le dossier « { $name } »
gui-history-vfolder-rename = Renommer le dossier en « { $name } »
gui-history-vfolder-move = Déplacer le dossier « { $name } »
gui-history-vfolder-delete = Supprimer un dossier
gui-history-vfolder-add = Ajouter des photos au dossier « { $name } »
gui-history-vfolder-remove = Retirer des photos du dossier « { $name } »

gui-library-fit-camera-look = Ajuster le rendu boîtier
gui-library-run-workshop = Lancer l’atelier…

gui-rule-field-import = importation

gui-rule-field-imported = date d’importation

gui-settings-imports = Importations

gui-settings-library = Bibliothèque

gui-library-window = Bibliothèque
gui-topology-library = Bibliothèque { $index }
gui-link-chip = Lié : { $name }
gui-link-chip-tip = Lié : { $name } ({ $id }) : ces panneaux travaillent ensemble, où qu’ils soient
gui-history-keyword-merge = Fusionner le mot-clé { $from } dans { $to }
gui-history-keyword-rename = Renommer le mot-clé { $from } en { $to }
gui-history-keyword-synonyms = Définir les synonymes du mot-clé { $from }

gui-history-library-redoing = Rétablissement de « { $step } »…

gui-history-library-refused = Annulation refusée : { $reason }

gui-library-keyword-add = Ajouter aux photos sélectionnées
gui-library-keyword-also = Met aussi à jour { $what }
gui-library-keyword-also-albums = albums intelligents : { $count }
gui-library-keyword-also-sources = sources d’import enregistrées : { $count }
gui-library-keyword-also-templates = modèles : { $count }
gui-library-keyword-drop = Ajouter { $keyword } à { $count } photos
gui-library-keyword-merge = Fusionner dans…
gui-library-keyword-merge-none = Aucun autre mot-clé où le fusionner
gui-library-keyword-merge-title = Fusionner « { $name } » dans
gui-library-keyword-not-changed = Le mot-clé n’a pas été changé : { $error }
gui-library-keyword-path = mot-clé
gui-library-keyword-remove = Retirer des photos sélectionnées
gui-library-keyword-rename = Renommer…
gui-library-keyword-rename-title = Renommer « { $name } »
gui-library-keyword-rename-verb = Renommer
gui-library-keyword-sources-moved = Sources d’import enregistrées dont les mots-clés suivent : { $count }
gui-library-keyword-synonyms = Synonymes…
gui-library-keyword-synonyms-field = Synonymes, séparés par des virgules
gui-library-keyword-synonyms-title = Synonymes de « { $name } »
gui-library-keyword-synonyms-verb = Enregistrer
gui-library-keyword-tip-synonyms = { $path } (aussi { $synonyms })
gui-library-keywords = Mots-clés
gui-library-keywords-none = Aucun mot-clé : écrivez les niveaux avec | (Animaux|Chien)

gui-history-meta-set = Modifier les métadonnées de { $count } photos
gui-history-marks-rate = Noter { $count } photos
gui-history-marks-flag = Marquer { $count } photos
gui-history-marks-label = Étiqueter { $count } photos
gui-history-marks-tag = Mots-clés sur { $count } photos
gui-history-marks-paste = Coller les marques sur { $count } photos
gui-library-meta-camera = Appareil
gui-library-meta-copyright = Copyright
gui-library-meta-copyright-tip = La mention de copyright des photos ; Entrée la donne à toutes les photos sélectionnées
gui-library-meta-location = Lieu
gui-library-meta-location-tip = Où les photos ont été prises, en latitude, longitude (45.764, 4.8357 ou 45°45'50"N, 4°50'9"E) ; Entrée le donne à toutes les photos sélectionnées
gui-library-meta-no-location = Aucune position
gui-library-meta-location-clear = Effacer le lieu
gui-library-meta-creator = Auteur
gui-library-meta-creator-tip = Qui a fait les photos ; Entrée le donne à toutes les photos sélectionnées
gui-library-meta-description = Description
gui-library-meta-description-tip = La description (légende) des photos ; quitter le champ la donne à toutes les photos sélectionnées
gui-library-meta-exposure = Exposition
gui-library-meta-flag-tip = Drapeau : retenir ou rejeter toutes les photos sélectionnées
gui-library-meta-labels-tip = Étiquettes de couleur : un clic ajoute ou retire une étiquette sur chaque photo sélectionnée, les autres gardées
gui-library-meta-lens = Objectif
gui-library-meta-mixed = ‹variable›
gui-library-meta-not-set = Les métadonnées n’ont pas été modifiées : { $error }
gui-library-meta-photos = { $count } photos sélectionnées
gui-library-meta-rating = Note
gui-library-meta-rating-tip = Note des photos sélectionnées ; un clic la donne à toutes
gui-library-meta-some-keywords = Certaines photos ont aussi d’autres mots-clés : ils sont gardés
gui-library-meta-taken = Prise le
gui-library-meta-template-apply = Appliquer
gui-library-meta-template-apply-tip = Appliquer le modèle aux photos sélectionnées (une seule annulation)
gui-library-meta-template-delete = Supprimer
gui-library-meta-template-delete-tip = Supprimer le modèle choisi
gui-library-meta-template-name = Nom du modèle
gui-library-meta-template-name-tip = Le nom du nouveau modèle
gui-library-meta-template-none = Aucun modèle
gui-library-meta-template-save = Enregistrer comme modèle
gui-library-meta-template-save-tip = Garder comme modèle la description, l’auteur, le copyright et les mots-clés que partagent les photos sélectionnées
gui-library-meta-template-tip = Modèles de métadonnées : des champs et mots-clés nommés, appliqués à la sélection
gui-library-meta-title = Titre
gui-library-meta-title-tip = Le titre des photos ; Entrée le donne à toutes les photos sélectionnées
gui-library-label-red-tip = Étiquette rouge
gui-library-label-yellow-tip = Étiquette jaune
gui-library-label-green-tip = Étiquette verte
gui-library-label-blue-tip = Étiquette bleue
gui-library-label-purple-tip = Étiquette violette
gui-library-flag-pick-tip = Marquer comme retenue
gui-library-flag-reject-tip = Rejeter
gui-library-mark-keys = { $what } ({ $keys })
ui-empty-no-photos = Pas encore de photos
ui-empty-no-photos-text = Importez des photos pour les voir ici.
ui-empty-no-photos-action = Importer des photos…
ui-empty-no-match = Aucune photo ne correspond
ui-empty-no-match-text = Essayez moins de mots, ou effacez la recherche.
ui-empty-no-match-action = Effacer la recherche
ui-empty-empty-album = Cet album est vide
ui-empty-empty-album-text = La Bibliothèque n’affiche que cet album, et il ne contient aucune photo.
ui-empty-empty-album-action = Afficher toutes les photos
ui-empty-no-jobs = Aucune tâche de fond
ui-empty-no-jobs-text = Les imports, exports et aperçus s’affichent ici pendant qu’ils tournent.
ui-empty-nothing-queued = Rien en attente
ui-empty-nothing-queued-text = Les retouches qui attendent d’être rendues s’affichent ici.
ui-empty-no-source = Pas encore de source
ui-empty-no-source-text = Ajoutez un dossier, une carte ou un compte d’où importer.
ui-empty-no-source-action = Ajouter une source…

gui-library-view = Afficher en

gui-library-view-details = Détails
gui-library-versions-as-cells = Afficher les versions en cellules

gui-library-view-list = Liste

gui-library-view-per-row = Vignettes, { $count } par ligne

gui-library-view-tip = Afficher les résultats en vignettes, tant par ligne, en liste, ou en détails par colonnes

gui-init-reimport = Vos photos

gui-init-reimport-about = Helios a été réinitialisé. Ses photos sont toujours dans ces dossiers : ajoutez-les de nouveau à la bibliothèque, là où elles sont. Rien n’est copié ni déplacé.

gui-init-reimport-toggle = Ajouter de nouveau ces photos, là où elles sont

gui-forget-open = Oublier les comptes…

gui-forget-wizard = Oublier les comptes

gui-forget-wizard-about = Les connexions des comptes et les clés d’IA qu’Helios garde dans le trousseau du système sont supprimées. Chaque compte se reconnecte. Les photos et la bibliothèque restent.

gui-forget-cancel = Quitter sans oublier les comptes ?

gui-forget-cancel-verb = Quitter

gui-forget-verb = Oublier les comptes

gui-reset-forget-accounts = Oublier aussi les comptes (leurs connexions et les clés d’IA du trousseau du système)

gui-library-sources = Sources

gui-library-sources-tip = Dossiers, albums, mots-clés et imports : choisir les photos affichées

gui-show-in-title = Montrer dans
gui-surface-compare = Comparer
gui-surface-compare-n = Comparer { $n }
gui-show-in-new = Nouvelle surface
gui-show-in-new-window = Nouvelle fenêtre
gui-surface-image = Image
gui-show-in-window = { $surface } (sa propre fenêtre)
gui-show-in = Montrer dans
gui-surface-target = ◎ Cible du double clic
gui-surface-target-tip = Un double clic dans une galerie montre la photo ici (Réglages : Le double clic montre la photo dans)

gui-zen-panel = Zen : { $panel }
gui-zen-centre = Zen : centre

gui-settings-agent-privacy = Données privées des agents
gui-settings-node-privacy = Données privées des nœuds
gui-settings-nodes = Nœuds
gui-nodes-intro = D’autres ordinateurs qui font tourner Helios, comme un NAS, et qui gardent ou sauvegardent les photos de la bibliothèque.
gui-nodes-file-unreadable = Ce fichier ne peut pas être lu : { $error }
gui-nodes-file-not-enrolment = Ce n’est pas un fichier d’inscription : créez-en un sur le nœud avec helios-node enrol
gui-nodes-file-version = La version de format { $version } de ce fichier d’inscription est inconnue de ce Helios : mettez Helios à jour, ou créez le fichier avec la même version
gui-nodes-file-expired = Ce fichier d’inscription a expiré : créez-en un nouveau sur le nœud
gui-nodes-file-incomplete = Ce fichier d’inscription est incomplet : créez-en un nouveau sur le nœud
gui-nodes-online = En ligne
gui-nodes-kind = Type
gui-nodes-version = Version
gui-nodes-health = Santé
gui-nodes-space = Espace
gui-nodes-ago-now = à l’instant
gui-nodes-ago-minutes = il y a { $n } min
gui-nodes-ago-hours = il y a { $n } h
gui-nodes-ago-days = il y a { $n } j
gui-nodes-folder-quota = { $used } utilisés sur un quota de { $quota }
gui-nodes-folder-free = { $free } libres sur { $capacity }
gui-nodes-folder-unknown = espace inconnu
gui-nodes-folder-preferred = préféré
gui-nodes-folder-redundant = redondant
gui-nodes-status-unknown = Inconnu : ce nœud ne le dit pas (un Helios plus ancien, ou pas encore joint)
gui-nodes-kind-headless = Nœud sans écran (un serveur, un NAS)
gui-nodes-kind-desktop = Ordinateur de bureau
gui-nodes-version-differs = Helios { $version } : cet ordinateur a { $own }
gui-nodes-version-same = Helios { $version }, comme cet ordinateur
gui-nodes-compat-gap = Pas à jour : { $node } a { $version }, ce Helios a { $own }
gui-nodes-compat-ahead = Ce Helios ({ $own }) est plus ancien que { $node } ({ $version }) : mettez cet ordinateur à jour
gui-nodes-compat-point = { $point } v{ $here } ici, v{ $there } là-bas
gui-nodes-compat-incompatible = Incompatible : { $points }
gui-nodes-compat-update = Mettre à jour { $node }
gui-nodes-compat-update-hint = Installez sur { $node } la version de Helios de cet ordinateur ({ $own }) : les points listés ne passent pas d'ici là
gui-nodes-system = Système : { $system } ({ $arch })
gui-nodes-uptime = En marche depuis { $hours } h
gui-nodes-health-checked = vérifiée { $ago }
gui-nodes-health-problem = { $n } points à voir, dont un problème ; { $checked }
gui-nodes-health-warning = { $n } avertissements ; { $checked }
gui-nodes-health-ok = tout va bien ; { $checked }
gui-nodes-health-pending = pas encore vérifiée
gui-nodes-health-line = Santé : { $health }
gui-nodes-jobs = { $n } tâches en cours (analyses, sauvegardes, imports)
gui-nodes-no-folders = Aucun dossier sûr
gui-nodes-latency = Répond en { $ms } ms
gui-nodes-detail-state = État
gui-nodes-detail-system = Système
gui-nodes-detail-folders = Dossiers sûrs
gui-nodes-detail-last-seen = Vu pour la dernière fois
gui-nodes-detail-latency = Latence
gui-nodes-detail-record = Fiche complète
gui-nodes-asleep = En veille depuis le { $day }
gui-nodes-refused = A refusé la liaison : il a peut-être été réinstallé
gui-nodes-offline = Hors ligne depuis le { $day }
gui-nodes-never = Pas encore joint
gui-nodes-listens = À l’écoute
gui-nodes-added = { $node } ajouté
gui-nodes-file-left = Le fichier d’inscription est toujours dans { $path } : il ne sert plus
gui-nodes-add-refused = { $node } n’a pas été ajouté : { $reason }
gui-nodes-adding-step = Ajout de { $node } : { $step }…
gui-nodes-add-unfinished = { $node } est inscrit, pas encore relié ({ $step }) : { $reason }
gui-nodes-step-enrolling = Inscription
gui-nodes-step-joining = Entrée dans la bibliothèque
gui-nodes-step-exchanging = Premier échange
gui-nodes-step-linking = Relié
gui-nodes-joining = En cours d’ajout : { $step }
gui-nodes-not-linked = Pas encore relié ({ $step }) : { $reason }
gui-nodes-resume-add = Terminer l’ajout
gui-nodes-file-detail = { $addresses } · certificat { $fingerprint } · valable jusqu’au { $day }
gui-nodes-delete-file = Supprimer le fichier d’inscription
gui-nodes-delete-file-title = Supprimer le fichier d’inscription ?
gui-nodes-delete-file-explain = Le nœud est ajouté : le fichier ne peut plus ajouter d’autre ordinateur, et le supprimer ne laisse rien derrière.
gui-nodes-delete-file-verb = Supprimer
gui-nodes-name = Nom
gui-nodes-member-name = Membre
gui-nodes-member-state = Adhésion
gui-nodes-member-founder = A fondé la bibliothèque le { $day }
gui-nodes-member-founder-undated = A fondé la bibliothèque
gui-nodes-member-admitted = Admis par { $node } le { $day }
gui-nodes-member-pending = Aucune admission reçue pour l’instant
gui-nodes-member-removed = Retiré de la bibliothèque le { $day }
gui-nodes-member-removed-undated = Retiré de la bibliothèque
gui-nodes-member-self = Cet ordinateur
gui-nodes-member-remove = Retirer de la bibliothèque
gui-nodes-member-remove-title = Retirer cet ordinateur de la bibliothèque ?
gui-nodes-member-remove-explain = Chaque membre l’apprend et cesse d’échanger avec lui. Il ne pourra plus rejoindre la bibliothèque.
gui-nodes-member-remove-verb = Retirer
gui-nodes-members-none = La bibliothèque n’a pas encore de membres : ils arrivent avec le premier nœud ajouté.
gui-nodes-state = État
gui-nodes-listen = Rôle d’écoute
gui-nodes-none = Aucun autre nœud connu : ajoutez-en un avec son fichier d’inscription.
gui-nodes-add-open = Ajouter un nœud…
gui-nodes-add = Ajouter un nœud
gui-nodes-add-about = Sur le nœud, helios-node enrol écrit un fichier d’inscription : apportez-le sur cet ordinateur, puis choisissez-le ici ou déposez-le sur Helios.
gui-nodes-add-step-file = Fichier d’inscription
gui-nodes-add-file = Fichier d’inscription
gui-nodes-add-file-help = Un fichier .enrol, valable un jour par défaut et pour un seul ordinateur
gui-nodes-add-step-node = Nœud
gui-nodes-add-node-about = Vérifiez que le certificat est celui que le nœud a affiché : Helios n’envoie rien à un autre.
gui-nodes-add-verb = Ajouter
gui-library-vfolder-offline-mixed = Ses photos sont sur des disques ou des nœuds hors de portée
gui-library-vfolder-drop-into-itself = Pas ici : un dossier ne peut pas aller dans lui-même ni dans un dossier qu’il contient
gui-library-vfolder-drop-move = Déplacer « { $name } » ici

gui-new-workspace-dialog = Choisir un dossier pour le nouvel espace de travail

gui-import-dialog = Choisir la carte ou le dossier à importer

gui-importer-folder-dialog = Choisir le dossier à importer depuis { $importer }

gui-importer-file-dialog = Choisir le fichier à importer depuis { $importer }

gui-export-folder-dialog = Choisir le dossier d’export

gui-nodes-add-file-dialog = Choisir un fichier d’inscription

gui-nodes-add-file-filter = Fichiers d’inscription

gui-plugin-setting-folder-dialog = Choisir le dossier pour « { $setting } »

gui-plugin-setting-file-dialog = Choisir le fichier pour « { $setting } »

gui-job-on-node = Sur { $node }

gui-library-where = Où est votre bibliothèque ?

gui-library-where-about = Le dossier de la bibliothèque contient le catalogue d’Helios, les aperçus et les réglages de vos photos.

gui-library-where-step = Bibliothèque

gui-library-where-mode = Bibliothèque

gui-library-where-new = Créer une nouvelle bibliothèque

gui-library-where-open = Ouvrir une bibliothèque existante

gui-library-where-folder = Dossier

gui-library-where-choose = Choisir le dossier de la bibliothèque

gui-library-where-verb = Continuer

gui-library-where-room = { $room } libres sur ce disque

gui-library-where-foreign = Ce dossier contient d’autres fichiers, pas une bibliothèque Helios : choisissez un dossier vide ou une bibliothèque existante.

gui-library-unreachable = Votre bibliothèque est introuvable

gui-library-unreachable-about = Helios ne crée pas de bibliothèque vide à sa place : branchez son disque, ou indiquez où elle se trouve maintenant.

gui-library-unreachable-why = Pourquoi

gui-library-unreachable-retry = Réessayer

gui-library-unreachable-or = Ou

gui-library-unreachable-locate = Retrouver la bibliothèque…

gui-library-unreachable-new = Créer une nouvelle bibliothèque…

gui-library-unreachable-new-empty = Une nouvelle bibliothèque est vide : les photos, albums et retouches de celle qui manque n’y sont pas.

gui-library-unreachable-missing = Le dossier est introuvable ; un disque a-t-il été débranché ?

gui-library-unreachable-empty = Le dossier est là, mais pas sa bibliothèque ; son disque est-il monté ?

gui-library-explorer-trash = Corbeille

gui-library-trash-none = La corbeille est vide

gui-library-trash-item-tip = Mise à la corbeille { $time }, { $size } : chaque copie est gardée jusqu’à ce que la corbeille soit vidée ou manque de place

gui-library-trash-summary = { $count } photos, { $size } sur { $quota }

gui-library-trash-restore = Restaurer

gui-library-trash-restore-tip = Remettre les photos choisies dans la bibliothèque

gui-library-trash-empty = Vider la corbeille…

gui-library-trash-empty-tip = Supprimer pour de bon toutes les photos de la corbeille, chaque copie sur chaque nœud

gui-trash-empty-nothing = La corbeille est vide

gui-trash-empty-title = Vider la corbeille de { $count } photos ({ $size } Mo) ?

gui-trash-empty-detail = Elles sont supprimées pour de bon : chaque copie, sur chaque nœud, aussitôt s’il est joignable, sinon à sa prochaine connexion. Impossible d’annuler.

gui-trash-empty-verb = Vider la corbeille

gui-trash-restored = { $count } photos remises dans la bibliothèque

gui-trash-emptied = La corbeille a été vidée : { $count } photos supprimées, chaque copie

gui-trash-not-changed = La corbeille n’a pas été modifiée : { $error }

errors-not-found = Le fichier ou le dossier n’est pas là.
errors-not-found-hint = Vérifiez que le disque qui le contient est branché, et qu’il n’a été ni déplacé ni supprimé.
errors-permission-denied = Le système n’autorise pas Helios à lire ou à écrire à cet endroit.
errors-permission-denied-hint = Vérifiez les droits du dossier, ou choisissez un dossier qui vous appartient.
errors-read-only = Le disque est en lecture seule.
errors-read-only-hint = Choisissez un autre dossier, ou déverrouillez le disque ou la carte.
errors-disk-full = Le disque est plein.
errors-disk-full-hint = Libérez de la place sur ce disque, ou choisissez-en un autre.
errors-already-exists = Un fichier du même nom est déjà là.
errors-already-exists-hint = Choisissez un autre nom ou un autre dossier.
errors-unreachable = Le réseau ne trouve aucun chemin vers l’autre ordinateur.
errors-unreachable-hint = Vérifiez que l’autre ordinateur est allumé et sur le même réseau.
errors-refused = L’autre ordinateur a refusé la connexion.
errors-refused-hint = Vérifiez qu’Helios tourne sur l’autre ordinateur, puis réessayez.
errors-timed-out = L’autre ordinateur n’a pas répondu à temps.
errors-timed-out-hint = Vérifiez que l’autre ordinateur est allumé et que le réseau fonctionne, puis réessayez.
errors-connection-lost = La connexion a été coupée.
errors-connection-lost-hint = Réessayez ; si cela se reproduit, vérifiez le réseau.
errors-unknown-host = Le réseau ne connaît pas le nom de l’autre ordinateur.
errors-unknown-host-hint = Vérifiez le nom ou l’adresse de l’ordinateur, et le réseau.
errors-auth = L’accès a été refusé : la connexion au compte manque ou a expiré.
errors-auth-hint = Reconnectez-vous, ou vérifiez les droits du compte.
errors-reason-hint = { $reason } { $hint }

gui-notice-job-failed = Échec : { $job }

gui-notice-job-show = Voir dans Activité

gui-jobs-open-notices = Ouvrir dans Notifications

gui-decisions-asks = { $count ->
    [one] { $count } question en attente
   *[other] { $count } questions en attente
}

gui-decisions-ask-close = Ranger : { $text }

gui-library-pane-none = Aucun autre volet : Fenêtre › Studio › Compare panes en ouvre deux
gui-library-pane-album-gone = L’album du volet n’existe plus
gui-library-pane-disk-folder = Pas vers un dossier sur le disque : les fichiers ne bougent jamais. Montrez-y un album ou un dossier virtuel
gui-library-pane-no-target = Le volet ne montre aucun album, collection rapide ou dossier virtuel où mettre des photos
gui-library-pane-same = Les deux volets montrent le même endroit
gui-library-pane-move-no-source = Ce volet ne montre aucun album, collection rapide ou dossier virtuel d’où sortir des photos : F5 les copie
gui-history-pane-move = Déplacer { $count } photos vers l’autre volet
gui-library-select = Sélectionner
gui-library-select-none = Ne rien sélectionner
gui-library-select-invert = Inverser la sélection
gui-library-select-similar = Sélectionner les semblables
gui-library-select-similar-day = Prises le même jour
gui-library-select-similar-stack = Dans la même pile
gui-library-marks-copy = Copier les marques
gui-library-marks-paste = Coller les marques
gui-library-marks-paste-overwrite = Coller les marques en remplaçant

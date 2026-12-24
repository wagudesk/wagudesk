// The messages of the API's error codes (api.rs) and of the tasks.
import { OPS_ACTIONS, opsError } from './opsMessages.js'

export function errorText(code, domains = '', max = 50) {
  if (opsError(code)) return opsError(code)
  switch (code) {
    case 'busy': return "Un autre changement de l'équipe est en cours : attendez qu'il se termine."
    case 'denied': return "Ce changement est réservé aux administrateurs de l'équipe."
    case 'exists': return "Cette personne fait déjà partie de l'équipe."
    case 'lastadmin': return "C'est le dernier administrateur de l'équipe : nommez d'abord un autre administrateur."
    case 'email': return 'Adresse e-mail invalide.'
    case 'name': return 'Le nom doit faire de 1 à 80 caractères.'
    case 'login': return "Cet identifiant est déjà pris dans l'équipe."
    case 'same': return 'Ce membre a déjà ce rôle.'
    case 'key': return "Ce n'est pas une clé OpenRouter (elle commence par sk-or-)."
    case 'nokey': return "L'équipe n'a pas de clé à elle."
    case 'ghuser': return "Ce compte GitHub n'existe pas : vérifiez l'identifiant (celui de github.com/<identifiant>)."
    case 'ghlogin': return 'Identifiant GitHub invalide : lettres, chiffres et tirets, 39 au plus.'
    case 'noghaccount': return "Ce membre n'a pas de compte GitHub enregistré."
    case 'ghnotyours': return "Cette installation GitHub n'est pas visible depuis votre compte GitHub : installez l'application vous-même, ou demandez à un propriétaire de l'organisation."
    case 'ghoff': return "La connexion à GitHub n'est pas encore ouverte."
    case 'ghconnected': return "Un GitHub est déjà connecté : déconnectez-le d'abord."
    case 'ghnone': return "Aucun GitHub n'est connecté."
    case 'ghname': return "Nom invalide : lettres, chiffres, - et _, 40 au plus (ni workspace, ni user-…)."
    case 'ghtaken': return 'Ce nom est déjà pris par un autre dépôt.'
    case 'ghthere': return 'Ce dépôt est déjà ajouté.'
    case 'ghnotseen': return "L'application ne voit pas ce dépôt : ajoutez-le dans ses réglages sur GitHub."
    case 'ghorg': return "Ce dépôt est géré par wagudesk, pas depuis cette page."
    case 'ghnorepo': return "Ce dépôt n'est plus là : rechargez la page."
    case 'ghbranch': return 'Nom de branche invalide.'
    case 'creating': return "Une autre équipe est en cours de création : attendez qu'elle soit prête."
    case 'teamid': return "Identifiant invalide : minuscules, chiffres et tirets, 40 au plus (pas « auth »)."
    case 'teamexists': return 'Cette équipe existe déjà.'
    case 'domain': return 'Domaine invalide (par exemple atelier.ch).'
    case 'admin': return "Premier admin : adresse e-mail ou nom invalide."
    case 'module': return 'Module inconnu.'
    case 'monthly': return 'Forfait invalide : plus de 0 et 1000 $ au plus (vide : celui par défaut).'
    case 'nochange': return 'Rien à changer.'
    case 'config': return 'Valeur refusée :'
    case 'slot': return "Ce secret n'est pas prévu pour l'équipe (la boîte ou le module n'est pas configuré)."
    case 'value': return 'Valeur invalide : une ligne, 4096 caractères au plus.'
    case 'noset': return "Ce secret n'est pas enregistré."
    case 'cp': return "Le changement n'a pas pu être lancé : réessayez dans un instant."
    case 'expired': return 'La page a expiré : rechargez-la et recommencez.'
    case 'payoff': return "Le paiement en ligne n'est pas encore ouvert. Réessayez plus tard ou écrivez à wagudesk."
    case 'pay': return "La page de paiement n'a pas pu s'ouvrir : rien n'a été débité. Réessayez dans un instant."
    case 'amount': return `Montant invalide : de 1 à ${max} $.`
    case 'network': return 'Le serveur ne répond pas : vérifiez la connexion et réessayez.'
    default: return "Le changement n'a pas abouti : réessayez dans un instant."
  }
}

export const ACTIONS = {
  'member.add': "Ajout d'un membre",
  'member.remove': "Retrait d'un membre",
  'member.role': 'Changement de rôle',
  'member.github': "Compte GitHub d'un membre",
  'byok.set': "Clé OpenRouter de l'équipe",
  'byok.remove': 'Retour au crédit wagudesk',
  'github.connect': 'Connexion de GitHub',
  'github.disconnect': 'Déconnexion de GitHub',
  'github.add': "Dépôt ajouté à l'assistant",
  'github.remove': "Dépôt retiré de l'assistant",
  'team.create': "Création de l'équipe",
  'team.settings': "Réglages de l'équipe",
  'secret.set': "Secret de l'équipe enregistré",
  'secret.remove': "Secret de l'équipe supprimé",
  'site.add': 'Nouveau site',
  'site.remove': "Retrait d'un site",
  ...OPS_ACTIONS,
  'config.agent': "Compétences de l'assistant",
  'config.signin': 'Domaines de connexion',
  'config.password': "Mot de passe d'un membre",
  'config.mail': 'Boîtes mail',
  'config.compta': 'Adresse du Dolibarr',
  'config.dns': 'Zones DNS',
  'config.browser': 'Sites du navigateur',
  'config.mqtt': 'Broker MQTT',
  'config.repos': 'Dépôts de code',
}
export const actionLabel = (a) => ACTIONS[a] ?? a ?? ''

/** Why a task failed, in words. */
export function failure(e = '') {
  if (e.includes('OpenRouter')) return "OpenRouter n'a pas accepté la clé : vérifiez-la (elle doit être active) et recommencez."
  if (e.includes('back as it was')) return "Le service n'a pas redémarré avec la nouvelle valeur : rien n'a changé, recommencez dans un instant."
  if (e.includes('push refused')) return "Le dépôt de l'équipe a changé entre-temps : rien n'a été modifié, recommencez."
  return `Le changement a échoué : ${e}`
}

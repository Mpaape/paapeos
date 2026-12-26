# PaapeFit: a training dashboard (inspiration)

Status: inspiration, not a decision. A decision would be an ADR.

**PaapeFit** is the name chosen for the health app. This page keeps what it
could borrow from a prompt written for another product. The plan and the brief
for agents are in [PaapeFit](paapefit.md).

The Health module today ([ADR 25](../adr/0025-personal-modules.md)) shows
the newest weight first, then the weighings and the workouts, read from
`wger`. It does not plan, compare or chart. Sleep, food and measurements are
missing (see [modules](modules.md)). The prompt below, written for
another product, has a shape worth borrowing.

## The prompt

Written for an assistant connected to a training account of another product.
The connection link that came with it carried a personal token and is **not**
kept here.

> **Crie meu painel de treino com os dados da minha conta.**
>
> 1. **Confira minha conexão.** Mostre quais apps estão conectados e desde
>    quando há registros. Se você não conseguir acessar a conta, me ajude a
>    conectar, um passo de cada vez. Se estiver tudo certo, siga em frente.
> 2. **Use o modelo oficial.** Baixe o modelo de um repositório com versão
>    fixa. Siga as instruções dessa versão, confira os arquivos antes de
>    usá-los e mantenha o visual do produto. Se algo falhar, diga o que
>    aconteceu e como resolver.
> 3. **Conheça meu objetivo.** Veja meu plano e meus próximos treinos.
>    Pergunte só o que ainda não souber, em uma única mensagem: qual é a
>    próxima prova ou meta; qual modalidade acompanhar mais de perto; os
>    últimos 30 dias ou outro período. Espere a resposta. Se eu disser
>    "pular", use os últimos 30 dias e todas as modalidades.
> 4. **Monte e confira meu painel.** Compare o que planejei com o que fiz.
>    Mostre a distribuição por zonas e a evolução da prontidão. Confira os
>    totais com a fonte e evite contar o mesmo treino duas vezes.
> 5. **Mostre o resultado.** Entregue o painel interativo em um arquivo HTML
>    privado. Resuma o período, destaque o que mais chama atenção para a meta
>    e avise se faltarem dados.
>
> **Privacidade.** Use apenas meus dados e minhas respostas. Não invente
> números, não altere meus treinos e não publique nem compartilhe meus
> arquivos.

## What is worth borrowing

| Idea in the prompt | What it would be in paapeOS |
|---|---|
| Check the connection and say since when there are records | A first block that names the adapter, whether it answers, and the date of the oldest record. Today a silent empty section looks like "no data" |
| One question, once, with a default ("skip" = 30 days, all sports) | A period and a goal as settings of the section, with a default of 30 days, instead of asking every time |
| Planned against done | Needs a plan. `wger` has routines; the `FitnessProvider` port reads only weighings and workouts, so this is a new read, not a new screen |
| Distribution by zone and readiness over time | Needs heart-rate zones and a readiness signal. Neither exists in the port. Gadgetbridge is listed as a wearable source but has no API (see [modules](modules.md)) |
| Check totals against the source, count a workout once | A rule for the adapter: a workout has a stable key from the product, and two reads of the same key are one workout. Worth a test with a fixture |
| One private HTML file | A section screen is already built from blocks (ADR 3, ADR 19), so a file is not needed for reading. An export is a separate question |
| Do not invent numbers, do not change workouts, do not publish | Already the rule: ports of personal capabilities only read, and nothing reaches a log or the audit text (ADR 25, points 4 and 6) |

## What does not fit

- **Fetching a template from the network and running it.** The prompt asks an
  assistant to download a versioned template. paapeOS draws screens from
  blocks it owns; it does not run downloaded markup. The useful part is the
  pinned version and the check of files before use, which is already how
  releases are verified.
- **Handing the data to an agent.** A health section is read by an agent only
  when the owner sets `agents = true` and the token belongs to someone the
  section admits. The prompt assumes the assistant reads everything; here that
  stays off by default.
- **A token in a link.** The link in the original carried a long-lived token in
  its query string. Anything like it belongs in `token_file`, never in a URL or
  in a document.

## Open questions

1. Is "plan" a read of `wger` routines, or a second source?
2. Where do zones and readiness come from, if the owner has no wearable with an
   API?
3. Does an export belong to the section, or to a command (`paapeos sections
   health --export`)?

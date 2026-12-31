import type { TypedDocumentString } from './gen/graphql.ts'

export { CustomersQuery, JobsQuery } from './queries.ts'

let token: () => string | undefined = () => undefined
export const setTokenSource = (from: typeof token) => {
  token = from
}

export async function request<Result, Variables>(query: TypedDocumentString<Result, Variables>, variables?: Variables): Promise<Result> {
  const headers: Record<string, string> = { 'content-type': 'application/json' }
  const t = token()
  if (t) headers.authorization = `Bearer ${t}`
  const res = await fetch('/graphql', { method: 'POST', headers, body: JSON.stringify({ query: query.toString(), variables }) })
  const body = (await res.json()) as { data?: Result; errors?: { message: string }[] }
  if (!body.data) throw new Error(body.errors?.[0]?.message ?? 'The workshop did not answer')
  return body.data
}

import { useQuery } from '@tanstack/react-query'
import { createFileRoute } from '@tanstack/react-router'
import { CustomersQuery, request } from '@workshop/api'
import { Card, CardHeader } from '@workshop/ui'

export const Route = createFileRoute('/customers')({ component: CustomersPage })

const columns = [
  { header: 'Name', id: 'name' },
  { header: 'Phone', id: 'phone' },
  { header: 'Notes', id: 'note' },
] as const

function CustomersPage() {
  const { data } = useQuery({ queryKey: ['customers'], queryFn: () => request(CustomersQuery) })
  return (
    <Card>
      <CardHeader title="Customers" description="Everyone with a bike here." />
      <table className="w-full text-left text-sm">
        <thead>
          <tr>
            {columns.map((c) => (
              <th key={c.id} className="py-2 font-medium">
                {c.header}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {data?.customers.map((c) => (
            <tr key={c.id} className="border-t border-border">
              {columns.map((k) => (
                <td key={k.id} className="py-2">
                  {c[k.id]}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </Card>
  )
}

import { graphql } from './gen/index.ts'

export const JobsQuery = graphql(`
  query Jobs {
    jobs {
      id
      bike
      work
      due
      daysLate
      customer { id name }
    }
  }
`)

export const CustomersQuery = graphql(`
  query Customers {
    customers { id name phone note }
  }
`)
